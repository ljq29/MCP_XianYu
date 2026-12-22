import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer as createHttpServer } from "node:http";
import { createServer as createNetServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { z } from "zod";
import { EgoMcpClient } from "../src/ego/client.js";
import { startHttpServer, type HttpServerHandle, type HttpServerOptions } from "../src/http-server.js";
import { redactSecrets } from "../src/mcp-server.js";
import type { AppConfig } from "../src/config.js";
import { InboxController } from "../src/xianyu/inbox.js";
import type { ItemDetail, SearchResult, XianyuToolService } from "../src/xianyu/types.js";

const TOKEN = "xy_unit_test_token_do_not_use";

const CONFIG: AppConfig = {
  xianyuListen: "127.0.0.1:8788",
  xianyuToken: TOKEN,
  egoMcpUrl: "http://127.0.0.1:1/mcp",
  egoMcpToken: "unused-in-tests",
  xianyuInboxPath: "data/xianyu-inbox.json",
  xianyuWatchIntervalMs: 30_000,
};

const SEARCH_RESULT: SearchResult = {
  keyword: "机械键盘",
  page: 1,
  pageSize: 20,
  totalPages: 3,
  count: 1,
  items: [
    {
      id: "812345678901",
      url: "https://www.goofish.com/item?id=812345678901",
      categoryId: "50023914",
      title: "Keychron Q1 客制化键盘",
      summary: "九成新，原装键帽",
      priceText: "¥680",
      price: 680,
      originalPrice: null,
      wantText: "25人想要",
      location: "杭州",
      sellerLabels: ["个人闲置"],
      imageUrl: "https://img.example.test/1.jpg",
    },
  ],
};

const ITEM_DETAIL: ItemDetail = {
  id: "812345678901",
  url: "https://www.goofish.com/item?id=812345678901",
  title: "Keychron Q1 客制化键盘",
  description: "自用键盘，功能正常。",
  priceText: "¥680",
  priceMin: 680,
  priceMax: 680,
  shippingText: "包邮",
  promotions: [],
  services: ["验货宝"],
  wantText: "25人想要",
  viewText: "300次浏览",
  seller: {
    id: "seller-1",
    name: "卖家",
    url: null,
    location: "杭州",
    lastActive: "2小时前来过",
    accountAge: "3年",
    soldText: "卖出 12 件",
    ratingText: "好评率 99%",
  },
  attributes: [{ name: "品牌", value: "Keychron" }],
  images: ["https://img.example.test/1.jpg"],
  fetchedAt: "2026-01-01T00:00:00.000Z",
  warnings: [],
};

interface RecordedCall {
  kind: "search" | "item" | "skus" | "images" | "chat" | "send";
  input: unknown;
}

function createService(options: { failItem?: Error } = {}): {
  service: XianyuToolService;
  calls: RecordedCall[];
} {
  const calls: RecordedCall[] = [];
  const service: XianyuToolService = {
    async search(input) {
      calls.push({ kind: "search", input });
      return { ...SEARCH_RESULT, keyword: input.keyword, page: input.page ?? 1, pageSize: input.limit ?? 20 };
    },
    async getItem(input) {
      calls.push({ kind: "item", input });
      if (options.failItem) {
        throw options.failItem;
      }
      return ITEM_DETAIL;
    },
    async getSkus(input) {
      calls.push({ kind: "skus", input });
      return {
        id: "812345678901",
        url: "https://www.goofish.com/item?id=812345678901",
        hasSku: true,
        selectedSkuId: "sku-1",
        priceText: "¥680",
        priceMin: 680,
        priceMax: 680,
        specifications: [{ id: "color", name: "颜色", options: [{ id: "black", value: "黑色", selectable: true, selected: true }] }],
        variants: [{ id: "sku-1", path: "black", specifications: [{ name: "颜色", value: "黑色" }], price: 680, priceText: "¥680", quantity: 2, soldOut: false, imageUrl: null }],
        fetchedAt: "2026-01-01T00:00:00.000Z",
      };
    },
    async getItemImages(input) {
      calls.push({ kind: "images", input });
      return {
        id: "812345678901",
        totalImages: 1,
        count: 1,
        images: [{ index: 1, url: "https://img.example.test/1.jpg", mimeType: "image/jpeg", data: "aGVsbG8=", byteLength: 5 }],
      };
    },
    async getChat(input) {
      calls.push({ kind: "chat", input });
      return {
        itemId: "812345678901",
        sellerId: "seller-1",
        sellerName: "卖家",
        conversationId: "chat-1",
        url: "https://www.goofish.com/im?conversationId=chat-1",
        messages: [{ sender: "seller", text: "还在的", time: "10:02" }],
        fetchedAt: "2026-01-01T00:00:00.000Z",
      };
    },
    async sendChatMessage(input) {
      calls.push({ kind: "send", input });
      return {
        itemId: "812345678901",
        sellerId: "seller-1",
        sellerName: "卖家",
        conversationId: "chat-1",
        sent: true,
        message: input.text,
        sentAt: "2026-01-01T00:00:01.000Z",
        receipt: {
          basis: "dom",
          inputCleared: true,
          messageAppeared: true,
          deliveryStatus: "sent",
          messageId: null,
          serverAck: null,
        },
      };
    },
  };
  return { service, calls };
}

interface RpcResponse {
  status: number;
  headers: Headers;
  body: unknown;
  text: string;
}

function parseBody(text: string, contentType: string | null): unknown {
  if (text === "") {
    return undefined;
  }
  if (contentType?.includes("text/event-stream")) {
    const line = text
      .split("\n")
      .filter((entry) => entry.startsWith("data:"))
      .map((entry) => entry.slice("data:".length).trim())
      .filter((entry) => entry !== "");
    return line.length > 0 ? JSON.parse(line[line.length - 1]) : undefined;
  }
  return JSON.parse(text);
}

function rpcHeaders(sessionId?: string): Record<string, string> {
  return {
    "content-type": "application/json",
    accept: "application/json, text/event-stream",
    authorization: `Bearer ${TOKEN}`,
    ...(sessionId ? { "mcp-session-id": sessionId } : {}),
  };
}

async function rpc(
  handle: HttpServerHandle,
  body: unknown,
  sessionId?: string,
  overrideHeaders: Record<string, string> = {},
): Promise<RpcResponse> {
  const response = await fetch(handle.mcpUrl, {
    method: "POST",
    headers: { ...rpcHeaders(sessionId), ...overrideHeaders },
    body: JSON.stringify(body),
  });
  const text = await response.text();
  return {
    status: response.status,
    headers: response.headers,
    text,
    body: parseBody(text, response.headers.get("content-type")),
  };
}

let nextId = 1;

function initialize(handle: HttpServerHandle, sessionId?: string): Promise<RpcResponse> {
  return rpc(
    handle,
    {
      jsonrpc: "2.0",
      id: nextId++,
      method: "initialize",
      params: {
        protocolVersion: "2025-06-18",
        capabilities: {},
        clientInfo: { name: "xianyu-mcp-tests", version: "0.0.0" },
      },
    },
    sessionId,
  );
}

async function freePort(): Promise<number> {
  return await new Promise((resolve, reject) => {
    const probe = createNetServer();
    probe.once("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const address = probe.address();
      const port = typeof address === "object" && address !== null ? address.port : 0;
      probe.close(() => resolve(port));
    });
  });
}

async function startTestServer(
  service: XianyuToolService,
  options: { serverOptions?: HttpServerOptions; inboxSetup?: (inboxPath: string) => void } = {},
): Promise<HttpServerHandle> {
  const port = await freePort();
  const dir = mkdtempSync(join(tmpdir(), "xianyu-inbox-test-"));
  const inboxPath = join(dir, "inbox.json");
  options.inboxSetup?.(inboxPath);
  const inbox = new InboxController({
    storePath: inboxPath,
    readChat: (itemId) => service.getChat({ idOrUrl: itemId, limit: 50 }),
  });
  const handle = await startHttpServer(
    { ...CONFIG, xianyuListen: `127.0.0.1:${port}` },
    service,
    inbox,
    options.serverOptions,
  );
  const close = handle.close;
  return {
    ...handle,
    close: async () => {
      inbox.stop();
      await close();
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

let currentHandle: HttpServerHandle;

before(async () => {
  const { service } = createService();
  currentHandle = await startTestServer(service);
});

after(async () => {
  await currentHandle?.close();
});

test("healthz is public and reports the service", async () => {
  const response = await fetch(`${currentHandle.url}/healthz`);
  assert.equal(response.status, 200);
  const body = (await response.json()) as { status: string; name: string; version: string; sessions: number };
  assert.equal(body.status, "ok");
  assert.equal(body.name, "xianyu");
  assert.equal(body.version, "0.1.0");
  assert.equal(typeof body.sessions, "number");
});

test("/mcp rejects requests without a valid bearer token", async () => {
  const unauthenticated = await fetch(currentHandle.mcpUrl, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "application/json, text/event-stream" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }),
  });
  assert.equal(unauthenticated.status, 401);
  assert.match(unauthenticated.headers.get("www-authenticate") ?? "", /^Bearer /);

  const wrongToken = await fetch(currentHandle.mcpUrl, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      accept: "application/json, text/event-stream",
      authorization: "Bearer xy_wrong_token",
    },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "initialize", params: {} }),
  });
  assert.equal(wrongToken.status, 401);

  const healthWithWrongMethod = await fetch(`${currentHandle.url}/healthz`, { method: "POST" });
  assert.equal(healthWithWrongMethod.status, 405);

  const unknownPath = await fetch(`${currentHandle.url}/nope`, { headers: { authorization: `Bearer ${TOKEN}` } });
  assert.equal(unknownPath.status, 404);
});

test("initialize creates a session, tools are callable and DELETE cleans it up", async () => {
  const init = await initialize(currentHandle);
  assert.equal(init.status, 200);
  const initBody = init.body as { result?: { serverInfo?: { name?: string; version?: string } } };
  assert.equal(initBody.result?.serverInfo?.name, "xianyu");
  assert.equal(initBody.result?.serverInfo?.version, "0.1.0");

  const sessionId = init.headers.get("mcp-session-id");
  assert.ok(sessionId, "initialize response must carry mcp-session-id");

  const initialized = await rpc(
    currentHandle,
    { jsonrpc: "2.0", method: "notifications/initialized" },
    sessionId,
  );
  assert.equal(initialized.status, 202);

  const list = await rpc(currentHandle, { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} }, sessionId);
  assert.equal(list.status, 200);
  const tools = (list.body as { result: { tools: Array<{ name: string }> } }).result.tools;
  assert.deepEqual(
    tools.map((tool) => tool.name).sort(),
    [
      "xianyu_ack_messages",
      "xianyu_get_chat",
      "xianyu_get_item",
      "xianyu_get_item_images",
      "xianyu_get_item_skus",
      "xianyu_read_inbox",
      "xianyu_search",
      "xianyu_send_chat_message",
      "xianyu_wait_for_messages",
      "xianyu_watch_chat",
      "xianyu_watch_status",
    ],
  );

  const search = await rpc(
    currentHandle,
    {
      jsonrpc: "2.0",
      id: nextId++,
      method: "tools/call",
      params: { name: "xianyu_search", arguments: { keyword: "机械键盘" } },
    },
    sessionId,
  );
  const searchResult = (
    search.body as {
      result: {
        isError?: boolean;
        content: Array<{ type: string; text: string }>;
        structuredContent?: Record<string, unknown>;
      };
    }
  ).result;
  assert.notEqual(searchResult.isError, true);
  assert.equal(searchResult.content[0].type, "text");
  assert.equal(searchResult.structuredContent?.keyword, "机械键盘");
  assert.equal(searchResult.structuredContent?.page, 1);
  assert.equal(searchResult.structuredContent?.pageSize, 20);
  assert.deepEqual(JSON.parse(searchResult.content[0].text), searchResult.structuredContent);

  const detail = await rpc(
    currentHandle,
    {
      jsonrpc: "2.0",
      id: nextId++,
      method: "tools/call",
      params: { name: "xianyu_get_item", arguments: { idOrUrl: "812345678901" } },
    },
    sessionId,
  );
  const detailResult = (detail.body as { result: { isError?: boolean; structuredContent?: Record<string, unknown> } })
    .result;
  assert.notEqual(detailResult.isError, true);
  assert.equal(detailResult.structuredContent?.id, "812345678901");
  assert.deepEqual(detailResult.structuredContent?.attributes, [{ name: "品牌", value: "Keychron" }]);

  const foreignSession = await rpc(
    currentHandle,
    { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} },
    "00000000-0000-4000-8000-000000000000",
  );
  assert.equal(foreignSession.status, 404);

  const deleted = await fetch(currentHandle.mcpUrl, {
    method: "DELETE",
    headers: rpcHeaders(sessionId),
  });
  assert.equal(deleted.status, 200);
  await deleted.arrayBuffer();

  const afterDelete = await rpc(
    currentHandle,
    { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} },
    sessionId,
  );
  assert.equal(afterDelete.status, 404);
});

test("tool failures become isError results with code and message, without leaking tokens", async () => {
  const failure = Object.assign(
    new Error(`ego call failed with Bearer ${TOKEN} and xy_leaked_token_value`),
    { code: "EGO_UNAVAILABLE" },
  );
  const { service } = createService({ failItem: failure });
  const handle = await startTestServer(service);
  const previous = currentHandle;
  currentHandle = handle;

  try {
    const init = await initialize(handle);
    const sessionId = init.headers.get("mcp-session-id");
    assert.ok(sessionId);

    const call = await rpc(
      handle,
      {
        jsonrpc: "2.0",
        id: nextId++,
        method: "tools/call",
        params: { name: "xianyu_get_item", arguments: { idOrUrl: "812345678901" } },
      },
      sessionId,
    );
    const result = (
      call.body as {
        result: { isError?: boolean; content: Array<{ text: string }>; structuredContent?: Record<string, unknown> };
      }
    ).result;
    assert.equal(result.isError, true);
    const payload = JSON.parse(result.content[0].text) as { code: string; message: string };
    assert.equal(payload.code, "EGO_UNAVAILABLE");
    assert.match(payload.message, /ego call failed/);
    assert.equal(result.structuredContent, undefined);

    const raw = JSON.stringify(call.body);
    assert.ok(!raw.includes(TOKEN), "the api token must never appear in a tool result");
    assert.ok(!raw.includes("xy_leaked_token_value"), "credentials in error messages must be redacted");

    const invalid = await rpc(
      handle,
      {
        jsonrpc: "2.0",
        id: nextId++,
        method: "tools/call",
        params: { name: "xianyu_get_item", arguments: {} },
      },
      sessionId,
    );
    const invalidResult = (invalid.body as { result: { isError?: boolean } }).result;
    assert.equal(invalidResult.isError, true);
  } finally {
    currentHandle = previous;
    await handle.close();
  }
});

test("healthz returns 503 when the inbox store is corrupt", async () => {
  const { service } = createService();
  const handle = await startTestServer(service, {
    inboxSetup: (inboxPath) => writeFileSync(inboxPath, "{ not valid json", "utf8"),
  });
  try {
    const response = await fetch(`${handle.url}/healthz`);
    assert.equal(response.status, 503);
    const body = (await response.json()) as { status: string; inbox: string; inboxError?: string };
    assert.equal(body.status, "error");
    assert.equal(body.inbox, "error");
    assert.match(body.inboxError ?? "", /Failed to load Xianyu inbox store/);
  } finally {
    await handle.close();
  }
});

test("healthz calls service.checkHealth when present and returns 503 on failure", async () => {
  const { service } = createService();
  let healthy = true;
  const checked = Object.assign(service, {
    async checkHealth() {
      if (!healthy) {
        throw new Error("ego-bridge unreachable Bearer xy_super_secret_token");
      }
    },
  }) as XianyuToolService;
  const handle = await startTestServer(checked);
  try {
    const ok = await fetch(`${handle.url}/healthz`);
    assert.equal(ok.status, 200);
    const okBody = (await ok.json()) as { status: string; inbox: string; ego: string };
    assert.equal(okBody.status, "ok");
    assert.equal(okBody.inbox, "ok");
    assert.equal(okBody.ego, "ok");

    healthy = false;
    const failed = await fetch(`${handle.url}/healthz`);
    assert.equal(failed.status, 503);
    const failedBody = (await failed.json()) as { status: string; ego: string; egoError?: string };
    assert.equal(failedBody.status, "error");
    assert.equal(failedBody.ego, "error");
    assert.ok(!JSON.stringify(failedBody).includes("xy_super_secret_token"));
  } finally {
    await handle.close();
  }
});

test("idle sessions expire and are swept, while active requests refresh the clock", async () => {
  const { service } = createService();
  const handle = await startTestServer(service, {
    serverOptions: { sessionIdleTimeoutMs: 600, sessionSweepIntervalMs: 30 },
  });
  try {
    const init = await initialize(handle);
    const sessionId = init.headers.get("mcp-session-id");
    assert.ok(sessionId);

    const refreshed = await rpc(
      handle,
      { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} },
      sessionId,
    );
    assert.equal(refreshed.status, 200);

    await new Promise((resolve) => setTimeout(resolve, 350));
    const stillAlive = await rpc(
      handle,
      { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} },
      sessionId,
    );
    assert.equal(stillAlive.status, 200, "a recent request should refresh the idle clock");

    await new Promise((resolve) => setTimeout(resolve, 900));
    const expired = await rpc(
      handle,
      { jsonrpc: "2.0", id: nextId++, method: "tools/list", params: {} },
      sessionId,
    );
    assert.equal(expired.status, 404, "an idle session should be removed by the sweeper");

    const health = await fetch(`${handle.url}/healthz`);
    const body = (await health.json()) as { sessions: number };
    assert.equal(body.sessions, 0);
  } finally {
    await handle.close();
  }
});

test("close() does not wait on the idle sweeper even with short intervals", async () => {
  const { service } = createService();
  const handle = await startTestServer(service, {
    serverOptions: { sessionIdleTimeoutMs: 50, sessionSweepIntervalMs: 10 },
  });
  const init = await initialize(handle);
  assert.ok(init.headers.get("mcp-session-id"));
  await handle.close();
  assert.equal(handle.httpServer.listening, false);
});

test("EgoMcpClient reconnects on a later call after a transport failure without replaying the failed script", async () => {
  const state = { down: false, calls: [] as string[] };
  const bridge = createHttpServer((req, res) => {
    void (async () => {
      if (state.down) {
        res.writeHead(503, { "content-type": "application/json" });
        res.end(JSON.stringify({ error: "unavailable" }));
        return;
      }
      if (req.method !== "POST") {
        res.writeHead(405);
        res.end();
        return;
      }
      const fake = new McpServer({ name: "fake-ego", version: "0.1.0" });
      fake.registerTool(
        "nodejs",
        { description: "fake", inputSchema: { script: z.string() } },
        async ({ script }) => {
          state.calls.push(script);
          return { content: [{ type: "text" as const, text: `ran:${script}` }] };
        },
      );
      const transport = new StreamableHTTPServerTransport({
        sessionIdGenerator: undefined,
        enableJsonResponse: true,
      });
      res.on("close", () => {
        void transport.close().catch(() => undefined);
        void fake.close().catch(() => undefined);
      });
      await fake.connect(transport);
      await transport.handleRequest(req, res);
    })().catch(() => {
      if (!res.headersSent) {
        res.writeHead(500);
        res.end();
      }
    });
  });
  await new Promise<void>((resolve) => bridge.listen(0, "127.0.0.1", () => resolve()));
  const address = bridge.address();
  const port = typeof address === "object" && address !== null ? address.port : 0;
  const client = new EgoMcpClient(`http://127.0.0.1:${port}/mcp`, "fake-token");

  try {
    await client.connect();
    assert.equal(await client.callNodejs("one"), "ran:one");

    state.down = true;
    await assert.rejects(client.callNodejs("two"), /nodejs.*call failed/);
    assert.deepEqual(state.calls, ["one"], "the failing call must not execute the script");

    state.down = false;
    assert.equal(await client.callNodejs("three"), "ran:three");
    assert.deepEqual(state.calls, ["one", "three"], "the failed script must not be replayed");
  } finally {
    await client.close();
    await new Promise<void>((resolve) => bridge.close(() => resolve()));
  }
});

test("redactSecrets removes bearer credentials and token-like values", () => {
  const redacted = redactSecrets("auth: Bearer abcdefgh12345 token=xy_abcdefghijk xy_secretvalue");
  assert.ok(!redacted.includes("abcdefgh12345"));
  assert.ok(!redacted.includes("xy_abcdefghijk"));
  assert.ok(!redacted.includes("xy_secretvalue"));
});

test("close() shuts the listener down", async () => {
  const { service } = createService();
  const handle = await startTestServer(service);
  const url = handle.url;
  await handle.close();
  assert.equal(handle.httpServer.listening, false);
  await assert.rejects(fetch(`${url}/healthz`));
});

test("the official MCP client can connect over HTTP and call all tools", async () => {
  const { service, calls } = createService();
  const handle = await startTestServer(service);
  const transport = new StreamableHTTPClientTransport(new URL(handle.mcpUrl), {
    requestInit: { headers: { Authorization: `Bearer ${TOKEN}` } },
  });
  const client = new Client({ name: "xianyu-mcp-tests", version: "0.0.0" });

  try {
    await client.connect(transport);
    const tools = await client.listTools();
    assert.deepEqual(
      tools.tools.map((tool) => tool.name).sort(),
      [
      "xianyu_ack_messages",
      "xianyu_get_chat",
      "xianyu_get_item",
      "xianyu_get_item_images",
      "xianyu_get_item_skus",
      "xianyu_read_inbox",
      "xianyu_search",
      "xianyu_send_chat_message",
      "xianyu_wait_for_messages",
      "xianyu_watch_chat",
      "xianyu_watch_status",
    ],
    );

    const search = await client.callTool({ name: "xianyu_search", arguments: { keyword: "相机", limit: 5 } });
    assert.notEqual(search.isError, true);
    assert.equal((search.structuredContent as Record<string, unknown> | undefined)?.keyword, "相机");
    assert.deepEqual(calls[0], { kind: "search", input: { keyword: "相机", page: 1, limit: 5 } });

    const detail = await client.callTool({
      name: "xianyu_get_item",
      arguments: { idOrUrl: "https://www.goofish.com/item?id=812345678901" },
    });
    assert.notEqual(detail.isError, true);
    assert.equal((detail.structuredContent as Record<string, unknown> | undefined)?.id, "812345678901");

    const skus = await client.callTool({ name: "xianyu_get_item_skus", arguments: { idOrUrl: "812345678901" } });
    assert.notEqual(skus.isError, true);
    assert.equal((skus.structuredContent as Record<string, unknown> | undefined)?.selectedSkuId, "sku-1");

    const images = await client.callTool({
      name: "xianyu_get_item_images",
      arguments: { idOrUrl: "812345678901", indexes: [1] },
    });
    assert.notEqual(images.isError, true);
    const imageParts = images.content.filter((part) => part.type === "image");
    assert.equal(imageParts.length, 1);
    assert.equal(imageParts[0]?.data, "aGVsbG8=");
    const metadata = images.structuredContent as { images?: Array<Record<string, unknown>> } | undefined;
    assert.equal(metadata?.images?.[0]?.data, undefined);

    const chat = await client.callTool({
      name: "xianyu_get_chat",
      arguments: { idOrUrl: "812345678901", limit: 10 },
    });
    assert.notEqual(chat.isError, true);
    const chatData = chat.structuredContent as { conversationId?: string; messages?: unknown[] } | undefined;
    assert.equal(chatData?.conversationId, "chat-1");
    assert.equal(chatData?.messages?.length, 1);
    assert.deepEqual(calls.at(-1), { kind: "chat", input: { idOrUrl: "812345678901", limit: 10 } });

    const sent = await client.callTool({
      name: "xianyu_send_chat_message",
      arguments: { idOrUrl: "812345678901", text: "你好，请问还在吗？", confirm: true },
    });
    assert.notEqual(sent.isError, true);
    assert.equal((sent.structuredContent as { sent?: boolean } | undefined)?.sent, true);
    assert.deepEqual(calls.at(-1), {
      kind: "send",
      input: { idOrUrl: "812345678901", text: "你好，请问还在吗？", confirm: true },
    });

    const unconfirmed = await client.callTool({
      name: "xianyu_send_chat_message",
      arguments: { idOrUrl: "812345678901", text: "不会发送", confirm: false },
    });
    assert.equal(unconfirmed.isError, true);
  } finally {
    await client.close();
    await handle.close();
  }
});

test("inbox tools are callable over MCP and ack validates its input", async () => {
  const { service } = createService();
  const handle = await startTestServer(service);
  const transport = new StreamableHTTPClientTransport(new URL(handle.mcpUrl), {
    requestInit: { headers: { Authorization: `Bearer ${TOKEN}` } },
  });
  const client = new Client({ name: "xianyu-mcp-tests", version: "0.0.0" });

  try {
    await client.connect(transport);

    const watched = await client.callTool({
      name: "xianyu_watch_chat",
      arguments: { idOrUrl: "812345678901", active: true },
    });
    assert.notEqual(watched.isError, true);
    const watchData = watched.structuredContent as { active?: boolean; conversation?: { itemId?: string } } | undefined;
    assert.equal(watchData?.active, true);
    assert.equal(watchData?.conversation?.itemId, "812345678901");

    const inbox = await client.callTool({
      name: "xianyu_read_inbox",
      arguments: { idOrUrl: "812345678901" },
    });
    assert.notEqual(inbox.isError, true);
    assert.equal((inbox.structuredContent as { pendingCount?: number } | undefined)?.pendingCount, 0);

    const timedOut = await client.callTool({
      name: "xianyu_wait_for_messages",
      arguments: { idOrUrl: "812345678901", timeoutSeconds: 1 },
    });
    assert.notEqual(timedOut.isError, true);
    assert.equal((timedOut.structuredContent as { status?: string } | undefined)?.status, "timeout");

    const invalidAck = await client.callTool({ name: "xianyu_ack_messages", arguments: {} });
    assert.equal(invalidAck.isError, true);

    const unwatched = await client.callTool({
      name: "xianyu_watch_chat",
      arguments: { idOrUrl: "812345678901", active: false },
    });
    assert.notEqual(unwatched.isError, true);
    assert.equal((unwatched.structuredContent as { removed?: boolean } | undefined)?.removed, true);
  } finally {
    await client.close();
    await handle.close();
  }
});

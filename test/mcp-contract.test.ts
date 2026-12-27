import assert from "node:assert/strict";
import test from "node:test";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { InMemoryTransport } from "@modelcontextprotocol/sdk/inMemory.js";
import type { CallToolResult, Tool } from "@modelcontextprotocol/sdk/types.js";
import { createMcpServer } from "../src/mcp-server.js";
import { XianyuError } from "../src/xianyu/errors.js";
import type { InboxController } from "../src/xianyu/inbox.js";
import type { XianyuToolService } from "../src/xianyu/types.js";

const itemId = "1100375123917";
const url = `https://www.goofish.com/item?id=${itemId}`;
const fetchedAt = "2026-12-16T00:00:00.000Z";

const conversation = {
  itemId,
  sellerId: "seller-1",
  sellerName: "卖家",
  conversationId: "chat-1",
  watchedAt: fetchedAt,
  seeded: true,
  lastPolledAt: fetchedAt,
  lastError: "blocked: login required",
  pendingCount: 1,
};

const message = {
  id: "msg-1",
  itemId,
  sellerId: "seller-1",
  sellerName: "卖家",
  conversationId: "chat-1",
  sender: "seller" as const,
  text: "在的",
  time: "10:01",
  status: "unread",
  messageId: "m-1",
  receivedAt: fetchedAt,
  ackedAt: null,
};

const service = {
  async search() {
    return {
      keyword: "机械键盘",
      page: 1,
      pageSize: 20,
      totalPages: 3,
      count: 1,
      items: [
        {
          id: itemId,
          url,
          categoryId: null,
          title: "机械键盘",
          summary: "机械键盘",
          priceText: "¥199",
          price: 199,
          originalPrice: null,
          wantText: "2人想要",
          location: "广东",
          sellerLabels: ["卖家信用极好"],
          imageUrl: null,
        },
      ],
    };
  },
  async getItem() {
    return {
      id: itemId,
      url,
      title: "机械键盘",
      description: "机械键盘描述",
      priceText: "¥199",
      priceMin: 199,
      priceMax: 199,
      shippingText: "包邮",
      promotions: [],
      services: [],
      wantText: "2人想要",
      viewText: null,
      seller: {
        id: "seller-1",
        name: "卖家",
        url: null,
        location: "广东",
        lastActive: null,
        accountAge: null,
        soldText: null,
        ratingText: null,
      },
      attributes: [{ name: "品牌", value: "其他" }],
      images: ["https://img.alicdn.com/bao/uploaded/a.jpg"],
      fetchedAt,
      warnings: [],
    };
  },
  async getSkus() {
    return {
      id: itemId,
      url,
      hasSku: true,
      selectedSkuId: null,
      priceText: "¥199-299",
      priceMin: 199,
      priceMax: 299,
      specifications: [
        {
          id: "spec-1",
          name: "颜色",
          options: [{ id: "opt-1", value: "黑色", selectable: true, selected: false }],
        },
      ],
      variants: [
        {
          id: "sku-1",
          path: "opt-1",
          specifications: [{ name: "颜色", value: "黑色" }],
          price: 199,
          priceText: "¥199",
          quantity: 3,
          soldOut: false,
          imageUrl: null,
        },
      ],
      fetchedAt,
    };
  },
  async getItemImages() {
    return {
      id: itemId,
      totalImages: 2,
      count: 1,
      images: [
        {
          index: 1,
          url: "https://img.alicdn.com/bao/uploaded/a.jpg",
          mimeType: "image/jpeg",
          data: "aGVsbG8=",
          byteLength: 5,
        },
      ],
    };
  },
  async getChat() {
    return {
      itemId,
      sellerId: "seller-1",
      sellerName: "卖家",
      conversationId: "chat-1",
      url: "https://www.goofish.com/im?conversationId=chat-1",
      messages: [{ sender: "seller" as const, text: "在的", time: "10:01" }],
      fetchedAt,
    };
  },
  async sendChatMessage() {
    return {
      itemId,
      sellerId: "seller-1",
      sellerName: "卖家",
      conversationId: "chat-1",
      sent: true as const,
      message: "还在吗",
      sentAt: fetchedAt,
      receipt: {
        basis: "dom+server" as const,
        inputCleared: true,
        messageAppeared: true,
        deliveryStatus: "sent" as const,
        messageId: "m-2",
        serverAck: {
          method: "POST",
          url: "https://www.goofish.com/api/sendMessage",
          httpStatus: 200,
          ok: true,
          messageId: "m-2",
          responseSnippet: "{}",
        },
      },
    };
  },
} as unknown as XianyuToolService;

const inbox = {
  async status() {
    return {
      watcher: { running: true, polling: false, intervalMs: 30000, maxWatched: 10 },
      conversations: [conversation],
      pendingCount: 1,
    };
  },
  async watch() {
    return conversation;
  },
  async unwatch() {
    return { itemId, removed: true };
  },
  async ensureWatched() {
    return conversation;
  },
  async waitForMessages() {
    return { status: "messages" as const, messages: [message], pendingCount: 1 };
  },
  async readInbox() {
    return { messages: [message], pendingCount: 1 };
  },
  async ackMessages() {
    return { acked: 1, ackedIds: ["msg-1"], pendingCount: 0 };
  },
} as unknown as InboxController;

async function connect(toolService: XianyuToolService = service) {
  const server = createMcpServer(toolService, inbox);
  const [clientTransport, serverTransport] = InMemoryTransport.createLinkedPair();
  const client = new Client({ name: "xianyu-contract-test", version: "0.1.0" });
  await Promise.all([server.connect(serverTransport), client.connect(clientTransport)]);
  return { client, server };
}

function structured(result: CallToolResult): Record<string, unknown> {
  assert.notEqual(result.isError, true, JSON.stringify(result.content));
  assert.ok(result.structuredContent, "success result must include structuredContent");
  return result.structuredContent as Record<string, unknown>;
}

test("server instructions and the send tool describe the seller communication rules", async () => {
  const { client, server } = await connect();
  try {
    const instructions = client.getInstructions() ?? "";
    assert.match(instructions, /purpose|用途/i);
    assert.match(instructions, /验货宝/);

    const { tools } = await client.listTools();
    const send = tools.find((tool) => tool.name === "xianyu_send_chat_message");
    assert.ok(send?.description, "send tool must have a description");
    assert.match(send.description, /purpose|用途/i);
    assert.match(send.description, /验货宝/);
  } finally {
    await client.close();
    await server.close();
  }
});

test("all tools expose meaningful output schemas and the status tool is registered", async () => {
  const { client, server } = await connect();
  try {
    const { tools } = await client.listTools();
    const expectedNames = [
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
    ];
    assert.deepEqual(tools.map((tool) => tool.name).sort(), expectedNames);

    for (const tool of tools) {
      assert.ok(tool.outputSchema, `${tool.name} must declare outputSchema`);
      assert.equal(tool.outputSchema?.type, "object", `${tool.name} output schema must be an object`);
      const properties = tool.outputSchema?.properties as Record<string, unknown> | undefined;
      assert.ok(properties && Object.keys(properties).length > 0, `${tool.name} output schema needs fields`);
      assert.equal(tool.outputSchema?.additionalProperties, false, `${tool.name} output schema must be closed`);
    }

    const byName = new Map(tools.map((tool) => [tool.name, tool] as const));
    const search = byName.get("xianyu_search") as Tool;
    const pageSchema = (search.inputSchema.properties as Record<string, { maximum?: number }>).page;
    assert.equal(pageSchema.maximum, 50);

    const statusTool = byName.get("xianyu_watch_status") as Tool;
    assert.equal(statusTool.annotations?.readOnlyHint, true);
    assert.equal(statusTool.annotations?.openWorldHint, false);
    assert.deepEqual(Object.keys(statusTool.inputSchema.properties ?? {}), []);
  } finally {
    await client.close();
    await server.close();
  }
});

test("every tool success payload validates against its output schema", async () => {
  const { client, server } = await connect();
  const calls: Array<[string, Record<string, unknown>]> = [
    ["xianyu_search", { keyword: "机械键盘" }],
    ["xianyu_get_item", { idOrUrl: itemId }],
    ["xianyu_get_item_skus", { idOrUrl: itemId }],
    ["xianyu_get_item_images", { idOrUrl: itemId, indexes: [1] }],
    ["xianyu_get_chat", { idOrUrl: itemId }],
    ["xianyu_send_chat_message", { idOrUrl: itemId, text: "还在吗", confirm: true }],
    ["xianyu_watch_chat", { idOrUrl: itemId, active: true }],
    ["xianyu_watch_chat", { idOrUrl: itemId, active: false }],
    ["xianyu_wait_for_messages", { idOrUrl: itemId, timeoutSeconds: 1 }],
    ["xianyu_read_inbox", { idOrUrl: itemId }],
    ["xianyu_ack_messages", { idOrUrl: itemId }],
    ["xianyu_watch_status", {}],
  ];
  try {
    for (const [name, args] of calls) {
      const result = (await client.callTool({ name, arguments: args })) as CallToolResult;
      structured(result);
    }

    const images = structured(
      (await client.callTool({ name: "xianyu_get_item_images", arguments: { idOrUrl: itemId, indexes: [1] } })) as CallToolResult,
    );
    const imagesList = images.images as Array<Record<string, unknown>>;
    assert.equal(imagesList[0]?.index, 1);
    assert.equal("data" in (imagesList[0] ?? {}), false);

    const status = structured((await client.callTool({ name: "xianyu_watch_status", arguments: {} })) as CallToolResult);
    assert.deepEqual(status.watcher, { running: true, polling: false, intervalMs: 30000, maxWatched: 10 });
    assert.equal(status.pendingCount, 1);
    const conversations = status.conversations as Array<Record<string, unknown>>;
    assert.equal(conversations[0]?.lastError, "blocked: login required");

    const rejected = (await client.callTool({
      name: "xianyu_search",
      arguments: { keyword: "机械键盘", page: 51 },
    })) as CallToolResult;
    assert.equal(rejected.isError, true);
  } finally {
    await client.close();
    await server.close();
  }
});

test("tool failures preserve the original error without success structured content", async () => {
  const failingService = {
    ...service,
    async search(): Promise<never> {
      throw new XianyuError("page_out_of_range", "Search page 2 is beyond the last available page", {
        details: { page: 2, totalPages: 1 },
      });
    },
  } as XianyuToolService;
  const { client, server } = await connect(failingService);
  try {
    const result = (await client.callTool({
      name: "xianyu_search",
      arguments: { keyword: "机械键盘", page: 2 },
    })) as CallToolResult;
    assert.equal(result.isError, true);
    assert.equal(result.structuredContent, undefined);
    const text = result.content.find((part) => part.type === "text");
    assert.ok(text && text.type === "text");
    assert.deepEqual(JSON.parse(text.text), {
      code: "page_out_of_range",
      message: "Search page 2 is beyond the last available page",
      details: { page: 2, totalPages: 1 },
    });
  } finally {
    await client.close();
    await server.close();
  }
});

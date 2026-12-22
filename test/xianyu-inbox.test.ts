import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import type { ChatMessage, ItemChatResult } from "../src/xianyu/chat.js";
import { XianyuError } from "../src/xianyu/errors.js";
import { diffNewMessages, InboxController, messageFingerprint } from "../src/xianyu/inbox.js";

function makeChat(itemId: string, messages: ChatMessage[]): ItemChatResult {
  return {
    itemId,
    sellerId: "seller-1",
    sellerName: "卖家",
    conversationId: "chat-1",
    url: "https://www.goofish.com/im?conversationId=chat-1",
    messages,
    fetchedAt: "2026-12-16T00:00:00.000Z",
  };
}

async function withTempStore<T>(run: (storePath: string) => Promise<T>): Promise<T> {
  const dir = mkdtempSync(join(tmpdir(), "xianyu-inbox-"));
  try {
    return await run(join(dir, "nested", "inbox.json"));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("diffNewMessages finds appended messages including repeated text and trimmed windows", () => {
  const current: ChatMessage[] = [
    { sender: "me", text: "你好", time: "10:00" },
    { sender: "seller", text: "在的", time: "10:01" },
    { sender: "seller", text: "在的", time: "10:01" },
    { sender: "me", text: "好的", time: "10:02" },
  ];

  const empty = diffNewMessages([], current);
  assert.equal(empty.length, 4);

  const unchanged = diffNewMessages(current.map(messageFingerprint), current);
  assert.deepEqual(unchanged, []);

  const appended: ChatMessage[] = [...current, { sender: "seller", text: "在的", time: "10:03" }];
  const next = diffNewMessages(current.map(messageFingerprint), appended);
  assert.deepEqual(next, [{ sender: "seller", text: "在的", time: "10:03" }]);

  const previousKeys = current.slice(0, 3).map(messageFingerprint);
  const trimmed = diffNewMessages(previousKeys, [
    ...current.slice(1, 3),
    { sender: "seller", text: "新消息", time: "10:03" },
  ]);
  assert.deepEqual(trimmed, [{ sender: "seller", text: "新消息", time: "10:03" }]);

  const reordered = diffNewMessages(current.map(messageFingerprint), [
    current[3]!,
    current[0]!,
    current[1]!,
    current[2]!,
  ]);
  assert.deepEqual(reordered, []);

  const statusOnly: ChatMessage[] = current.map((message, index) =>
    index === 3 ? { ...message, status: "read" } : message,
  );
  assert.deepEqual(diffNewMessages(current.map(messageFingerprint), statusOnly), []);
});

test("diffNewMessages prefers stable message ids and conservatively deduplicates without ids", () => {
  const previous: ChatMessage[] = [
    { sender: "seller", text: "第一条", time: "10:00", messageId: "m-1" },
    { sender: "seller", text: "第二条", time: "10:01", messageId: "m-2" },
  ];

  const timeChanged: ChatMessage[] = [
    { sender: "seller", text: "第二条", time: "10:09", status: "read", messageId: "m-2" },
    { sender: "seller", text: "第一条", time: "昨天", messageId: "m-1" },
  ];
  assert.deepEqual(diffNewMessages(previous.map(messageFingerprint), timeChanged), []);

  const added: ChatMessage[] = [
    ...timeChanged,
    { sender: "seller", text: "第二条", time: "10:09", messageId: "m-3" },
  ];
  assert.deepEqual(diffNewMessages(previous.map(messageFingerprint), added), [added[2]]);

  const legacySnapshot = [["seller", "第一条", "10:00"].join("\u0000")];
  const withId: ChatMessage = { sender: "seller", text: "第一条", time: "10:00", messageId: "m-1" };
  assert.deepEqual(diffNewMessages(legacySnapshot, [withId]), []);

  const once: ChatMessage[] = [{ sender: "seller", text: "在的", time: "10:01" }];
  const twice: ChatMessage[] = [once[0]!, { sender: "seller", text: "在的", time: "10:01" }];
  assert.deepEqual(diffNewMessages(once.map(messageFingerprint), twice), [twice[1]]);

  const changedTimeWithoutId: ChatMessage[] = [{ sender: "seller", text: "在的", time: "10:05" }];
  assert.deepEqual(diffNewMessages(once.map(messageFingerprint), changedTimeWithoutId), []);

  const partialOverlap: ChatMessage[] = [
    currentFirst(),
    { sender: "seller", text: "新来的", time: "10:03" },
  ];
  assert.deepEqual(diffNewMessages(previous.map(messageFingerprint), partialOverlap), [partialOverlap[1]]);
});

function currentFirst(): ChatMessage {
  return { sender: "seller", text: "第二条", time: "10:01", messageId: "m-2" };
}

test("watch records a baseline and polling appends only new incoming messages", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("1100", [
      { sender: "me", text: "你好，还在吗", time: "10:00" },
      { sender: "seller", text: "在的", time: "10:01" },
    ]);
    let currentTime = Date.parse("2026-12-16T00:00:00.000Z");
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
      now: () => new Date(currentTime),
    });

    const watched = await controller.watch("1100");
    assert.equal(watched.itemId, "1100");
    assert.equal(watched.seeded, true);
    assert.equal(watched.pendingCount, 0);
    assert.deepEqual((await controller.readInbox()).messages, []);

    chat = makeChat("1100", [
      { sender: "me", text: "你好，还在吗", time: "10:00" },
      { sender: "seller", text: "在的", time: "10:01" },
      { sender: "me", text: "包邮吗", time: "10:02" },
      { sender: "seller", text: "包的", time: "10:03", status: "unread", messageId: "m-2" },
    ]);
    currentTime += 1000;
    await controller.pollOnce();

    const first = await controller.readInbox();
    assert.equal(first.pendingCount, 1);
    assert.equal(first.messages[0]?.text, "包的");
    assert.equal(first.messages[0]?.sender, "seller");
    assert.equal(first.messages[0]?.status, "unread");
    assert.equal(first.messages[0]?.messageId, "m-2");
    assert.equal(first.messages[0]?.sellerName, "卖家");

    currentTime += 1000;
    await controller.pollOnce();
    assert.equal((await controller.readInbox()).pendingCount, 1);

    chat = makeChat("1100", [
      { sender: "me", text: "你好，还在吗", time: "10:00" },
      { sender: "seller", text: "在的", time: "10:01" },
      { sender: "me", text: "包邮吗", time: "10:02" },
      { sender: "seller", text: "包的", time: "10:03", status: "read", messageId: "m-2" },
      { sender: "seller", text: "今天能发", time: "10:04" },
    ]);
    currentTime += 1000;
    await controller.pollOnce();
    const second = await controller.readInbox();
    assert.equal(second.pendingCount, 2);
    assert.deepEqual(second.messages.map((message) => message.text), ["包的", "今天能发"]);

    const acked = await controller.ackMessages({ ids: [second.messages[0]!.id] });
    assert.equal(acked.acked, 1);
    assert.equal(acked.pendingCount, 1);
    const remaining = await controller.readInbox();
    assert.deepEqual(remaining.messages.map((message) => message.text), ["今天能发"]);

    const ackedAll = await controller.ackMessages({ idOrUrl: "https://www.goofish.com/item?id=1100" });
    assert.equal(ackedAll.acked, 1);
    assert.equal(ackedAll.pendingCount, 0);

    const unwatched = await controller.unwatch("1100");
    assert.equal(unwatched.removed, true);
    assert.equal((await controller.status()).conversations.length, 0);
  });
});

test("ensureWatched seeds after the sent message and captures replies without replaying history", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("2200", []);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });

    const watched = await controller.ensureWatched("2200", "  还在吗 ");
    assert.equal(watched?.seeded, false);

    chat = makeChat("2200", [
      { sender: "seller", text: "旧消息", time: "09:00" },
      { sender: "me", text: "还在吗", time: "10:00" },
      { sender: "seller", text: "在的，刚看到", time: "10:01" },
    ]);
    await controller.pollOnce();

    const inbox = await controller.readInbox();
    assert.equal(inbox.pendingCount, 1);
    assert.equal(inbox.messages[0]?.text, "在的，刚看到");
    const status = await controller.status();
    assert.equal(status.conversations[0]?.seeded, true);
  });
});

test("inbox persists messages and acknowledgements across controller instances", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("3300", [{ sender: "seller", text: "第一条", time: "10:00" }]);
    const first = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });
    await first.watch("3300");
    chat = makeChat("3300", [
      { sender: "seller", text: "第一条", time: "10:00" },
      { sender: "seller", text: "第二条", time: "10:05" },
    ]);
    await first.pollOnce();
    assert.equal((await first.readInbox()).pendingCount, 1);

    let reloadedChat = chat;
    const second = new InboxController({
      storePath,
      readChat: async () => reloadedChat,
      pollIntervalMs: 1000,
    });
    const loaded = await second.readInbox();
    assert.equal(loaded.pendingCount, 1);
    assert.equal(loaded.messages[0]?.text, "第二条");
    assert.equal((await second.status()).conversations[0]?.itemId, "3300");

    await second.ackMessages({ ids: [loaded.messages[0]!.id] });
    reloadedChat = makeChat("3300", [
      { sender: "seller", text: "第一条", time: "10:00" },
      { sender: "seller", text: "第二条", time: "10:05" },
      { sender: "seller", text: "第三条", time: "10:06" },
    ]);
    await second.pollOnce();
    const after = await second.readInbox();
    assert.deepEqual(after.messages.map((message) => message.text), ["第三条"]);
  });
});

test("waitForMessages resolves when polling appends a message and times out when idle", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("4400", [{ sender: "seller", text: "基线", time: "09:00" }]);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });
    await controller.watch("4400");

    const timedOut = await controller.waitForMessages({ timeoutMs: 30 });
    assert.equal(timedOut.status, "timeout");
    assert.equal(timedOut.pendingCount, 0);

    const waiting = controller.waitForMessages({ timeoutMs: 2000, idOrUrl: "4400" });
    chat = makeChat("4400", [
      { sender: "seller", text: "基线", time: "09:00" },
      { sender: "seller", text: "新回复", time: "10:00" },
    ]);
    await controller.pollOnce();
    const result = await waiting;
    assert.equal(result.status, "messages");
    assert.equal(result.pendingCount, 1);
    assert.equal(result.messages[0]?.text, "新回复");

    await controller.ackMessages({ ids: [result.messages[0]!.id] });
    controller.stop();
    const stopped = await controller.waitForMessages({ timeoutMs: 1000 });
    assert.equal(stopped.status, "timeout");
  });
});

test("watch enforces the conversation limit and ack requires a selector", async () => {
  await withTempStore(async (storePath) => {
    const controller = new InboxController({
      storePath,
      readChat: async (itemId) => makeChat(itemId, []),
      pollIntervalMs: 1000,
      maxWatched: 1,
    });

    await controller.watch("1");
    await assert.rejects(controller.watch("2"), (error) => {
      return error instanceof XianyuError && error.code === "watch_limit_reached";
    });
    await assert.rejects(controller.ackMessages({}), (error) => {
      return error instanceof XianyuError && error.code === "invalid_ack";
    });
  });
});

test("polling enqueues only seller messages", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("7000", []);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });
    await controller.watch("7000");
    chat = makeChat("7000", [
      { sender: "me", text: "我发的", time: "10:00" },
      { sender: "unknown", text: "系统提示", time: "10:01" },
      { sender: "seller", text: "卖家回复", time: "10:02" },
    ]);
    await controller.pollOnce();
    const inbox = await controller.readInbox();
    assert.deepEqual(inbox.messages.map((message) => message.text), ["卖家回复"]);
  });
});

test("polling passes the saved conversationId so delisted chats can recover", async () => {
  await withTempStore(async (storePath) => {
    const baseline: ChatMessage[] = [{ sender: "seller", text: "基线", time: "09:00" }];
    let delisted = false;
    const seen: Array<string | null | undefined> = [];
    const controller = new InboxController({
      storePath,
      readChat: async (itemId, conversationId) => {
        seen.push(conversationId);
        if (delisted && !conversationId) {
          throw new Error("item delisted");
        }
        const messages: ChatMessage[] = delisted
          ? [...baseline, { sender: "seller", text: "下架后回复", time: "10:00" }]
          : baseline;
        return makeChat(itemId, messages);
      },
      pollIntervalMs: 1000,
    });
    await controller.watch("6600");
    assert.equal(seen[0], null);

    delisted = true;
    await controller.pollOnce();
    assert.equal(seen[1], "chat-1");
    const inbox = await controller.readInbox();
    assert.deepEqual(inbox.messages.map((message) => message.text), ["下架后回复"]);
  });
});

test("concurrent watch calls recheck capacity after readChat resolves", async () => {
  await withTempStore(async (storePath) => {
    const resolvers = new Map<string, () => void>();
    const controller = new InboxController({
      storePath,
      maxWatched: 1,
      pollIntervalMs: 1000,
      readChat: (itemId) =>
        new Promise<ItemChatResult>((resolve) => {
          resolvers.set(itemId, () => resolve(makeChat(itemId, [])));
        }),
    });
    const first = controller.watch("1");
    const second = controller.watch("2");
    while (resolvers.size < 2) {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    resolvers.get("1")!();
    await new Promise((resolve) => setTimeout(resolve, 0));
    resolvers.get("2")!();
    const results = await Promise.allSettled([first, second]);
    assert.equal(results[0].status, "fulfilled");
    assert.equal(results[1].status, "rejected");
    if (results[1].status === "rejected") {
      assert.ok(results[1].reason instanceof XianyuError);
      assert.equal(results[1].reason.code, "watch_limit_reached");
    }
  });
});

test("avoid unnecessary persists when nothing substantive changed", async () => {
  await withTempStore(async (storePath) => {
    let currentTime = Date.parse("2026-12-16T00:00:00.000Z");
    let chat = makeChat("7700", [{ sender: "seller", text: "基线", time: "09:00" }]);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
      now: () => new Date(currentTime),
    });
    await controller.watch("7700");
    const storeAfterWatch = JSON.parse(readFileSync(storePath, "utf8")) as {
      conversations: Record<string, { lastPolledAt: string | null; snapshot: string[] }>;
      messages: Array<{ text: string }>;
    };
    assert.equal(storeAfterWatch.conversations["7700"]?.lastPolledAt, "2026-12-16T00:00:00.000Z");

    currentTime += 5000;
    await controller.pollOnce();
    const storeAfterIdle = JSON.parse(readFileSync(storePath, "utf8")) as typeof storeAfterWatch;
    assert.equal(storeAfterIdle.conversations["7700"]?.lastPolledAt, "2026-12-16T00:00:00.000Z");
    assert.equal(
      (await controller.status()).conversations[0]?.lastPolledAt,
      "2026-12-16T00:00:05.000Z",
    );
    assert.deepEqual(storeAfterIdle.messages, []);

    chat = makeChat("7700", [
      { sender: "seller", text: "基线", time: "09:00" },
      { sender: "seller", text: "新回复", time: "10:00" },
    ]);
    currentTime += 1000;
    await controller.pollOnce();
    const storeAfterNew = JSON.parse(readFileSync(storePath, "utf8")) as typeof storeAfterWatch;
    assert.equal(storeAfterNew.messages.length, 1);
    assert.equal(storeAfterNew.conversations["7700"]?.lastPolledAt, "2026-12-16T00:00:06.000Z");

    const restarted = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });
    await restarted.pollOnce();
    const inbox = await restarted.readInbox();
    assert.deepEqual(inbox.messages.map((message) => message.text), ["新回复"]);
  });
});

test("retention only evicts acknowledged messages and keeps nextSeq unique", async () => {
  await withTempStore(async (storePath) => {
    let chat = makeChat("8800", []);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
      maxMessages: 2,
    });
    await controller.watch("8800");

    chat = makeChat("8800", [
      { sender: "seller", text: "m1", time: "10:00" },
      { sender: "seller", text: "m2", time: "10:01" },
    ]);
    await controller.pollOnce();
    const first = await controller.readInbox();
    assert.deepEqual(first.messages.map((message) => message.text), ["m1", "m2"]);

    await controller.ackMessages({ ids: first.messages.map((message) => message.id) });

    chat = makeChat("8800", [
      ...chat.messages,
      { sender: "seller", text: "m3", time: "10:02" },
    ]);
    await controller.pollOnce();
    let store = JSON.parse(readFileSync(storePath, "utf8")) as {
      nextSeq: number;
      messages: Array<{ id: string; text: string; ackedAt: string | null }>;
    };
    assert.deepEqual(store.messages.map((message) => message.text), ["m2", "m3"]);
    assert.notEqual(store.messages[0]?.ackedAt, null);

    chat = makeChat("8800", [
      ...chat.messages,
      { sender: "seller", text: "m4", time: "10:03" },
    ]);
    await controller.pollOnce();
    store = JSON.parse(readFileSync(storePath, "utf8"));
    assert.deepEqual(store.messages.map((message) => message.text), ["m3", "m4"]);
    assert.equal(store.messages.every((message) => message.ackedAt === null), true);

    chat = makeChat("8800", [
      ...chat.messages,
      { sender: "seller", text: "m5", time: "10:04" },
    ]);
    await controller.pollOnce();
    store = JSON.parse(readFileSync(storePath, "utf8"));
    assert.deepEqual(store.messages.map((message) => message.text), ["m3", "m4", "m5"]);

    const pending = await controller.readInbox();
    assert.deepEqual(pending.messages.map((message) => message.text), ["m3", "m4", "m5"]);
    const ids = store.messages.map((message) => message.id);
    assert.equal(new Set(ids).size, ids.length);
    assert.ok(store.nextSeq > 5);

    const restarted = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
      maxMessages: 2,
    });
    assert.deepEqual(
      (await restarted.readInbox()).messages.map((message) => message.text),
      ["m3", "m4", "m5"],
    );
  });
});

test("version 1 stores with legacy snapshots load and do not replay old messages", async () => {
  await withTempStore(async (storePath) => {
    mkdirSync(dirname(storePath), { recursive: true });
    writeFileSync(
      storePath,
      JSON.stringify({
        version: 1,
        nextSeq: 2,
        conversations: {
          "9900": {
            itemId: "9900",
            sellerId: "seller-1",
            sellerName: "卖家",
            conversationId: "chat-1",
            watchedAt: "2026-12-15T00:00:00.000Z",
            seeded: true,
            snapshot: [["seller", "旧消息", "10:00"].join("\u0000")],
            seedAfterMeText: null,
            lastPolledAt: "2026-12-15T00:00:00.000Z",
            lastError: null,
            failureCount: 0,
            nextAttemptAt: null,
          },
        },
        messages: [
          {
            id: "msg-1",
            itemId: "9900",
            sellerId: "seller-1",
            sellerName: "卖家",
            conversationId: "chat-1",
            sender: "seller",
            text: "旧消息",
            time: "10:00",
            status: null,
            messageId: null,
            receivedAt: "2026-12-15T00:00:00.000Z",
            ackedAt: null,
          },
        ],
      }),
      "utf8",
    );
    const chat = makeChat("9900", [
      { sender: "seller", text: "旧消息", time: "10:00", messageId: "m-old" },
      { sender: "seller", text: "新消息", time: "10:05", messageId: "m-new" },
    ]);
    const controller = new InboxController({
      storePath,
      readChat: async () => chat,
      pollIntervalMs: 1000,
    });
    assert.equal((await controller.readInbox()).pendingCount, 1);
    assert.equal((await controller.status()).conversations[0]?.conversationId, "chat-1");
    await controller.pollOnce();
    const inbox = await controller.readInbox();
    assert.deepEqual(inbox.messages.map((message) => message.text), ["旧消息", "新消息"]);
    assert.deepEqual(inbox.messages.map((message) => message.id), ["msg-1", "msg-2"]);
  });
});

test("poll failures are recorded and backed off before retrying", async () => {
  await withTempStore(async (storePath) => {
    let calls = 0;
    let currentTime = Date.parse("2026-12-16T00:00:00.000Z");
    const controller = new InboxController({
      storePath,
      readChat: async () => {
        calls += 1;
        throw new Error("chat page exploded");
      },
      pollIntervalMs: 1000,
      now: () => new Date(currentTime),
    });
    await controller.ensureWatched("5500");

    await controller.pollOnce();
    assert.equal(calls, 1);
    const status = await controller.status();
    assert.equal(status.conversations[0]?.lastError, "chat page exploded");

    await controller.pollOnce();
    assert.equal(calls, 1, "backed off conversation should not be retried before nextAttemptAt");

    currentTime += 60_000;
    await controller.pollOnce();
    assert.equal(calls, 2);
  });
});

import assert from "node:assert/strict";
import test from "node:test";
import {
  buildChatReadScript,
  buildChatSendScript,
  parseChatData,
  parseSentMessage,
  type RawChatData,
} from "../src/xianyu/chat.js";

const FETCHED_AT = "2026-12-13T00:00:00.000Z";
const SENT_AT = "2026-12-13T00:00:01.000Z";

test("parseChatData cleans messages, directions, times, and conversation data", () => {
  const data: RawChatData = {
    sellerId: 2200123456,
    sellerName: "  闲鱼卖家  ",
    conversationId: "conv-42",
    url: "https://www.goofish.com/im?conversationId=conv-42&itemId=1100",
    messages: [
      { text: "  你好\n 在吗？ ", sender: "self", time: "10:01" },
      { content: "在的，可以小刀", direction: "incoming", time: "10:02" },
      { message: "   ", sender: "me" },
      "  系统提示：对方已读  ",
      { text: "这个还在吗", isSelf: 0, timestamp: 1699999999 },
    ],
  };

  const result = parseChatData("1100", data, FETCHED_AT);

  assert.equal(result.itemId, "1100");
  assert.equal(result.sellerId, "2200123456");
  assert.equal(result.sellerName, "闲鱼卖家");
  assert.equal(result.conversationId, "conv-42");
  assert.equal(result.url, "https://www.goofish.com/im?conversationId=conv-42&itemId=1100");
  assert.equal(result.fetchedAt, FETCHED_AT);
  assert.deepEqual(result.messages, [
    { sender: "me", text: "你好 在吗？", time: "10:01" },
    { sender: "seller", text: "在的，可以小刀", time: "10:02" },
    { sender: "unknown", text: "系统提示：对方已读", time: null },
    { sender: "seller", text: "这个还在吗", time: null },
  ]);
});

test("parseChatData falls back from url and seller id for the conversation id", () => {
  const fromUrl = parseChatData(
    "2",
    {
      sellerId: "9001",
      url: "https://www.goofish.com/im?cid=cid-77&itemId=2",
      messages: [],
    },
    FETCHED_AT,
  );
  assert.equal(fromUrl.conversationId, "cid-77");
  assert.equal(fromUrl.sellerName, null);

  const fromHash = parseChatData(
    "3",
    { url: "https://www.goofish.com/im#/chat?chatId=hash-5", messages: [] },
    FETCHED_AT,
  );
  assert.equal(fromHash.conversationId, "hash-5");

  const fromSeller = parseChatData(
    "4",
    { sellerId: "seller-8", url: "https://www.goofish.com/im?itemId=4", messages: [] },
    FETCHED_AT,
  );
  assert.equal(fromSeller.conversationId, "seller-8");
});

test("parseChatData rejects non-http urls and tolerates missing fields", () => {
  const result = parseChatData(
    "5",
    { url: "javascript:alert(1)", messages: null },
    FETCHED_AT,
  );

  assert.equal(result.url, "");
  assert.equal(result.sellerId, null);
  assert.equal(result.sellerName, null);
  assert.equal(result.conversationId, null);
  assert.deepEqual(result.messages, []);

  const empty = parseChatData("6", {}, FETCHED_AT);
  assert.deepEqual(empty, {
    itemId: "6",
    sellerId: null,
    sellerName: null,
    conversationId: null,
    url: "",
    messages: [],
    fetchedAt: FETCHED_AT,
  });
});

test("parseChatData maps every supported sender hint and keeps unknown when absent", () => {
  const data: RawChatData = {
    messages: [
      { text: "a", sender: "OUTGOING" },
      { text: "b", sender: "other" },
      { text: "c" },
      { text: "d", self: true },
      { text: "e", self: false },
      { text: "f", direction: 1 },
      { text: "g", direction: 0 },
      { text: "h", from: "seller" },
      { text: "i", role: "moderator" },
      { text: "j", isMine: true, timeText: "昨天" },
    ],
  };

  const result = parseChatData("7", data, FETCHED_AT);

  assert.deepEqual(
    result.messages.map((message) => message.sender),
    ["me", "seller", "unknown", "me", "seller", "me", "seller", "seller", "unknown", "me"],
  );
  assert.equal(result.messages[9]?.time, "昨天");
  assert.equal(result.messages[0]?.time, null);
});

test("parseChatData skips malformed entries and preserves repeated text", () => {
  const data = {
    messages: [
      null,
      { text: 42 },
      { text: "好的" },
      { text: "好的" },
      "   ",
      undefined,
    ],
  } as unknown as RawChatData;

  const result = parseChatData("8", data, FETCHED_AT);

  assert.deepEqual(result.messages, [
    { sender: "unknown", text: "好的", time: null },
    { sender: "unknown", text: "好的", time: null },
  ]);
});

test("parseSentMessage echoes the original message and derives conversation data", () => {
  const result = parseSentMessage(
    "55",
    {
      sellerId: "9",
      sellerName: " 卖家 ",
      url: "https://www.goofish.com/im?conversationId=c9&itemId=55",
      messages: [],
      sent: true,
      inputCleared: true,
      messageAppeared: true,
    },
    "  你好，还在吗？ ",
    SENT_AT,
  );

  assert.deepEqual(result, {
    itemId: "55",
    sellerId: "9",
    sellerName: "卖家",
    conversationId: "c9",
    sent: true,
    message: "  你好，还在吗？ ",
    sentAt: SENT_AT,
    receipt: {
      basis: "dom",
      inputCleared: true,
      messageAppeared: true,
      deliveryStatus: "sent",
      messageId: null,
      serverAck: null,
    },
  });
});

test("parseChatData extracts message status and message id when present", () => {
  const result = parseChatData(
    "57",
    {
      messages: [
        { text: "在的", sender: "seller", time: "10:02", status: "已读", messageId: "m-1" },
        { text: "好的", sender: "me", deliveryStatus: "delivered" },
        { text: "嗯", sender: "seller", status: "bogus" },
      ],
    },
    FETCHED_AT,
  );

  assert.deepEqual(result.messages, [
    { sender: "seller", text: "在的", time: "10:02", status: "read", messageId: "m-1" },
    { sender: "me", text: "好的", time: null, status: "delivered" },
    { sender: "seller", text: "嗯", time: null },
  ]);
});

test("parseSentMessage reports DOM delivery status, message id and server ack", () => {
  const result = parseSentMessage(
    "58",
    {
      sellerId: "9",
      url: "https://www.goofish.com/im?conversationId=c9",
      sent: true,
      inputCleared: true,
      messageAppeared: true,
      deliveryStatus: "unread",
      messageId: "m-9",
      serverAck: {
        method: "post",
        url: "/api/message/send",
        httpStatus: 200,
        ok: true,
        messageId: "srv-9",
        responseSnippet: "{\"success\":true}",
      },
    },
    "在吗",
    SENT_AT,
  );

  assert.deepEqual(result.receipt, {
    basis: "dom+server",
    inputCleared: true,
    messageAppeared: true,
    deliveryStatus: "unread",
    messageId: "m-9",
    serverAck: {
      method: "POST",
      url: "/api/message/send",
      httpStatus: 200,
      ok: true,
      messageId: "srv-9",
      responseSnippet: "{\"success\":true}",
    },
  });
});

test("parseSentMessage falls back to the server ack message id", () => {
  const result = parseSentMessage(
    "59",
    {
      sent: true,
      inputCleared: true,
      messageAppeared: true,
      serverAck: { url: "https://www.goofish.com/api/send", httpStatus: 200, ok: true, messageId: "srv-1" },
    },
    "你好",
    SENT_AT,
  );

  assert.equal(result.receipt.basis, "dom+server");
  assert.equal(result.receipt.messageId, "srv-1");
  assert.equal(result.receipt.deliveryStatus, "sent");
  assert.equal(result.receipt.serverAck?.method, "POST");
});

test("parseSentMessage falls back to the seller id and rejects empty messages", () => {
  const result = parseSentMessage(
    "56",
    { sellerId: "123", sent: true, inputCleared: true, messageAppeared: true },
    "在",
    SENT_AT,
  );
  assert.equal(result.conversationId, "123");
  assert.equal(result.sellerName, null);

  assert.throws(() => parseSentMessage("56", {}, "   ", SENT_AT), /non-empty/);
  assert.throws(() => parseSentMessage("56", {}, "", SENT_AT), /non-empty/);
});

test("parseSentMessage requires explicit sent, inputCleared, and messageAppeared confirmations", () => {
  assert.throws(
    () => parseSentMessage("60", { inputCleared: true, messageAppeared: true }, "你好", SENT_AT),
    /not confirmed as sent/,
  );
  assert.throws(
    () => parseSentMessage("60", { sent: false, inputCleared: true, messageAppeared: true }, "你好", SENT_AT),
    /not confirmed as sent/,
  );
  assert.throws(
    () => parseSentMessage("60", { sent: true, inputCleared: true }, "你好", SENT_AT),
    /inputCleared and messageAppeared/,
  );
  assert.throws(
    () => parseSentMessage("60", { sent: true, messageAppeared: true }, "你好", SENT_AT),
    /inputCleared and messageAppeared/,
  );
  assert.throws(
    () => parseSentMessage("60", { sent: true, inputCleared: true, messageAppeared: "true" }, "你好", SENT_AT),
    /inputCleared and messageAppeared/,
  );
});

test("parseSentMessage ignores unrelated, failed, or non-send server acks", () => {
  const base = {
    sent: true,
    inputCleared: true,
    messageAppeared: true,
  };
  const unrelated = parseSentMessage(
    "61",
    { ...base, serverAck: { method: "POST", url: "/api/track/ping", httpStatus: 200, ok: true, messageId: "x" } },
    "你好",
    SENT_AT,
  );
  assert.equal(unrelated.receipt.basis, "dom");
  assert.equal(unrelated.receipt.serverAck, null);
  assert.equal(unrelated.receipt.messageId, null);

  const failed = parseSentMessage(
    "61",
    { ...base, serverAck: { method: "POST", url: "/api/message/send", httpStatus: 500, ok: false, messageId: "x" } },
    "你好",
    SENT_AT,
  );
  assert.equal(failed.receipt.basis, "dom");
  assert.equal(failed.receipt.serverAck, null);

  const nonPost = parseSentMessage(
    "61",
    { ...base, serverAck: { method: "GET", url: "/api/message/send", httpStatus: 200, ok: true, messageId: "x" } },
    "你好",
    SENT_AT,
  );
  assert.equal(nonPost.receipt.serverAck, null);
  assert.equal(nonPost.receipt.basis, "dom");
});

test("buildChatReadScript opens p2, clicks the chat entry, and reads messages", () => {
  const script = buildChatReadScript("1100375123917", 20);

  assert.match(script, /getPage\("p2"\)/);
  assert.match(script, /text="聊一聊"/);
  assert.match(script, /https:\/\/www\.goofish\.com\/item\?id=/);
  assert.match(script, /item-user-container/);
  assert.match(script, /conversationId/);
  assert.match(script, /\[class\*="msg-text-card"\]/);
  assert.match(script, /\[class\*="message-item"\]/);
  assert.match(script, /\\d\{1,2\}:\\d\{2\}/);
  assert.match(script, /slice\(-args\.limit\)/);
  assert.doesNotMatch(script, /slice\(-limit\)/);
  assert.match(script, /messages: state\.messages/);
  assert.match(script, /已读\|未读\|已送达\|送达/);
  assert.match(script, /data-message-id/);
  assert.match(script, /status: "blocked"/);
  assert.match(script, /status: "missing"/);
  assert.match(script, /const INPUT = \{"id":"1100375123917","limit":20\};/);
  assert.equal(script.includes('text="发送"'), false);
  assert.equal(/收货地址|订单|立即购买|确认购买/.test(script), false);
  assert.equal(script.includes("${"), false);
});

test("buildChatReadScript clamps the limit and rejects empty item ids", () => {
  assert.match(buildChatReadScript("1", 0), /const INPUT = \{"id":"1","limit":1\};/);
  assert.throws(() => buildChatReadScript("  ", 10), /item id/);
});

test("buildChatSendScript fills, verifies, sends, and confirms the message", () => {
  const text = "你好，还在吗？";
  const script = buildChatSendScript("1100375123917", text);

  assert.match(script, /getPage\("p2"\)/);
  assert.match(script, /text="聊一聊"/);
  assert.match(script, /text="发 送"/);
  assert.match(script, /text="发送"/);
  assert.match(script, /data-xianyu-chat-input/);
  assert.match(script, /\.fill\(CHAT_INPUT, INPUT\.text\)/);
  assert.match(script, /did not retain the full message/);
  assert.match(script, /cleared && appeared/);
  assert.match(script, /__xianyuNetCapture/);
  assert.match(script, /appendedSince\(baselineMessages, state\.messages\)/);
  assert.match(script, /status: "unconfirmed"/);
  assert.match(script, /status: "ok"/);
  assert.match(script, /inputCleared: true/);
  assert.match(script, /messageAppeared: true/);
  assert.match(script, /serverAck: serverAck/);
  assert.match(script, /sent: true/);
  assert.match(script, /message: INPUT\.text/);
  assert.match(script, /"text":"你好，还在吗？"/);
  assert.equal(script.includes("${"), false);
  assert.equal(/收货地址|订单|立即购买|确认购买/.test(script), false);
});

test("buildChatReadScript supports safe page labels and direct conversation ids", () => {
  const defaultScript = buildChatReadScript("42", 10);
  assert.match(defaultScript, /getPage\("p2"\)/);
  assert.match(defaultScript, /const INPUT = \{"id":"42","limit":10\};/);
  assert.equal(defaultScript.includes('"conversationId":"'), false);

  const watcherScript = buildChatReadScript("42", 10, {
    pageLabel: "watcher-chat_1",
    conversationId: "conv-abc",
  });
  assert.match(watcherScript, /getPage\("watcher-chat_1"\)/);
  assert.match(watcherScript, /const INPUT = \{"id":"42","limit":10,"conversationId":"conv-abc"\};/);
  assert.match(watcherScript, /https:\/\/www\.goofish\.com\/im\?conversationId=/);
  assert.match(watcherScript, /encodeURIComponent\(CONVERSATION_ID\)/);
  assert.match(watcherScript, /openChatByConversation/);
  assert.match(watcherScript, /did not open the requested conversation/);

  for (const badLabel of ["", 'p"2', "p2);alert(1)//", "../p2", "1p2", "p2 p3", "p2\n"]) {
    assert.throws(() => buildChatReadScript("42", 10, { pageLabel: badLabel }), /pageLabel/);
  }
  assert.throws(() => buildChatReadScript("42", 10, { conversationId: "  " }), /conversationId/);
  assert.throws(
    () => buildChatReadScript("42", 10, { conversationId: "conv\nother" }),
    /conversationId/,
  );
  assert.throws(
    () => buildChatReadScript("42", 10, { pageLabel: 42 as unknown as string }),
    /pageLabel/,
  );
});

test("buildChatReadScript verifies chat pages belong to the requested item", () => {
  const script = buildChatReadScript("1100375123917", 20);
  assert.match(script, /itemEvidenceFromUrl/);
  assert.match(script, /pageItemEvidence/);
  assert.match(script, /verifyPopupPage/);
  assert.match(script, /belongs to a different item than/);
  assert.match(script, /could not be verified for item/);
  assert.match(script, /data-item-id/);
  assert.match(script, /ITEM_PARAM_NAMES/);
  assert.match(script, /evidence\.status === "match"/);
  assert.equal(/return task\.page\(popup\.label\);/.test(script), false);

  const sendScript = buildChatSendScript("1100375123917", "你好");
  assert.match(sendScript, /verifyPopupPage/);
  assert.match(sendScript, /belongs to a different item than/);
});

test("buildChatReadScript rejects a popup chat page that belongs to another item", async () => {
  const itemUrl = "https://www.goofish.com/item?id=1100375123917";
  const popupUrl = "https://www.goofish.com/im?itemId=9999999999999";
  const itemPage = {
    label: "p2",
    goto: async () => undefined,
    waitForFunction: async () => true,
    url: async () => itemUrl,
    click: async () => ({ popups: [{ label: "popup-1" }] }),
    evaluate: async (fn: (arg?: unknown) => unknown, arg?: unknown) => {
      const source = String(fn);
      if (source.includes("item-user-container")) {
        return { sellerId: "seller-1", sellerName: "卖家" };
      }
      if (source.includes("document.title")) {
        return { url: itemUrl, title: "商品", text: "" };
      }
      if (arg === '[class*="item-main-info--"]') {
        return true;
      }
      return false;
    },
  };
  const popupPage = {
    label: "popup-1",
    url: async () => popupUrl,
    evaluate: async () => false,
    waitForFunction: async () => true,
  };
  const task = {
    page: () => popupPage,
    pages: async () => [],
    tabs: async () => [],
    adopt: async (page: unknown) => page,
  };
  const script = buildChatReadScript("1100375123917", 20);
  const run = new Function(
    "getPage",
    "task",
    `return (async () => {\n${script}\n})();`,
  ) as (getPage: (label: string) => unknown, task: unknown) => Promise<unknown>;

  await assert.rejects(
    () => run(async () => itemPage, task),
    /belongs to a different item than 1100375123917/,
  );
});

test("buildChatReadScript reads a delisted item chat directly by conversation id", async () => {
  const conversationId = "conv-delisted";
  const imUrl = `https://www.goofish.com/im?conversationId=${conversationId}`;
  const labels: string[] = [];
  const visited: string[] = [];
  const page = {
    label: "watcher-chat",
    goto: async (url: string) => {
      visited.push(url);
    },
    url: async () => imUrl,
    evaluate: async (fn: (arg?: unknown) => unknown) => {
      const source = String(fn);
      if (source.includes("args.candidates")) {
        return {
          url: imUrl,
          title: "聊天",
          blocked: false,
          missing: false,
          input: { kind: "textarea", count: 1, value: "" },
          messages: [{ sender: "seller", text: "还在的", time: "10:02" }],
        };
      }
      if (source.includes("document.title")) {
        return { url: imUrl, title: "聊天", text: "" };
      }
      if (source.includes("document.querySelector")) {
        return true;
      }
      return false;
    },
  };
  const task = {
    page: () => page,
    pages: async () => [],
    tabs: async () => [],
    adopt: async (candidate: unknown) => candidate,
  };
  const script = buildChatReadScript("123", 20, {
    pageLabel: "watcher-chat",
    conversationId,
  });
  const run = new Function(
    "getPage",
    "task",
    `return (async () => {\n${script}\n})();`,
  ) as (getPage: (label: string) => unknown, task: unknown) => Promise<{
    status: string;
    requestedId: string;
    data?: { conversationId?: string | null; url?: string; messages?: unknown[] };
  }>;

  const result = await run(async (label: string) => {
    labels.push(label);
    return page;
  }, task);

  assert.deepEqual(labels, ["watcher-chat"]);
  assert.deepEqual(visited, [imUrl]);
  assert.equal(result.status, "ok");
  assert.equal(result.requestedId, "123");
  assert.equal(result.data?.conversationId, conversationId);
  assert.equal(result.data?.url, imUrl);
  assert.deepEqual(result.data?.messages, [{ sender: "seller", text: "还在的", time: "10:02" }]);
});

test("buildChatReadScript restricts evidence to goofish.com hosts and rejects conflicts", async () => {
  const script = buildChatReadScript("1100375123917", 20);
  assert.match(script, /function isGoofishHostname/);
  assert.match(script, /host === "goofish\.com"/);
  assert.match(script, /host\.endsWith\("\.goofish\.com"\)/);
  assert.match(script, /function parseGoofishUrl/);
  assert.match(script, /isGoofishHostname\(parsed\.hostname\)/);
  assert.match(script, /did not open the requested conversation on goofish\.com/);
  assert.match(script, /conflict = true/);
  assert.match(script, /!dom\.allowed \|\| dom\.conflict/);

  const itemUrl = "https://www.goofish.com/item?id=1100375123917";
  const makeItemPage = () => ({
    label: "p2",
    goto: async () => undefined,
    waitForFunction: async () => true,
    url: async () => itemUrl,
    click: async () => ({ popups: [{ label: "popup-1" }] }),
    evaluate: async (fn: (arg?: unknown) => unknown, arg?: unknown) => {
      const source = String(fn);
      if (source.includes("item-user-container")) {
        return { sellerId: "seller-1", sellerName: "卖家" };
      }
      if (source.includes("document.title")) {
        return { url: itemUrl, title: "商品", text: "" };
      }
      if (arg === '[class*="item-main-info--"]') {
        return true;
      }
      return false;
    },
  });
  const runWithPopup = async (popupUrl: string, domResult: unknown) => {
    const popupPage = {
      label: "popup-1",
      url: async () => popupUrl,
      evaluate: async (fn: (arg?: unknown) => unknown) => {
        const source = String(fn);
        if (source.includes("goofishHost")) {
          return domResult;
        }
        return false;
      },
      waitForFunction: async () => true,
    };
    const task = {
      page: () => popupPage,
      pages: async () => [],
      tabs: async () => [],
      adopt: async (candidate: unknown) => candidate,
    };
    const run = new Function(
      "getPage",
      "task",
      `return (async () => {\n${script}\n})();`,
    ) as (getPage: (label: string) => unknown, task: unknown) => Promise<unknown>;
    return await run(async () => makeItemPage(), task);
  };

  await assert.rejects(
    () => runWithPopup("https://evil.example/im?itemId=1100375123917", false),
    /belongs to a different item than 1100375123917/,
  );
  await assert.rejects(
    () => runWithPopup("https://goofish.com.evil.example/im?itemId=1100375123917", false),
    /belongs to a different item than 1100375123917/,
  );
  await assert.rejects(
    () =>
      runWithPopup(
        "https://www.goofish.com/im?itemId=1100375123917&itemId=999999",
        { allowed: true, match: true, conflict: false },
      ),
    /belongs to a different item than 1100375123917/,
  );
  await assert.rejects(
    () =>
      runWithPopup(
        "https://www.goofish.com/im?itemId=1100375123917",
        { allowed: true, match: true, conflict: true },
      ),
    /belongs to a different item than 1100375123917/,
  );
});

test("buildChatReadScript rejects a conversation redirect away from goofish.com", async () => {
  const conversationId = "conv-redirect";
  let now = 1_000_000;
  const page = {
    label: "p2",
    goto: async () => undefined,
    url: async () => `https://evil.example/im?conversationId=${conversationId}`,
    evaluate: async (fn: (arg?: unknown) => unknown) => {
      const source = String(fn);
      if (source.includes("args.candidates")) {
        return {
          url: `https://evil.example/im?conversationId=${conversationId}`,
          title: "",
          blocked: false,
          missing: false,
          input: { kind: "textarea", count: 1, value: "" },
          messages: [{ sender: "seller", text: "还在的", time: "10:02" }],
        };
      }
      return false;
    },
  };
  const task = {
    page: () => page,
    pages: async () => [],
    tabs: async () => [],
    adopt: async (candidate: unknown) => candidate,
  };
  const script = buildChatReadScript("123", 20, { conversationId });
  const run = new Function(
    "getPage",
    "task",
    "Date",
    `return (async () => {\n${script}\n})();`,
  ) as (getPage: (label: string) => unknown, task: unknown, date: unknown) => Promise<unknown>;
  const fakeDate = {
    now: () => {
      now += 100000;
      return now;
    },
  };

  await assert.rejects(
    () => run(async () => page, task, fakeDate),
    /did not open the requested conversation on goofish\.com/,
  );
});

test("buildChatSendScript multiset diff handles duplicates, message ids, and sender checks", async () => {
  const text = "你好";
  const script = buildChatSendScript("123", text);
  assert.match(script, /messageIdentity/);
  assert.match(script, /remaining\.get\(key\)/);
  assert.match(script, /entry && entry\.sender === "me"/);

  const runScenario = async (
    baselineMessages: unknown[],
    afterMessages: unknown[],
  ): Promise<{ status: string; data?: { messageAppeared?: boolean; messageId?: string | null; inputCleared?: boolean }; detail?: unknown }> => {
    const itemUrl = "https://www.goofish.com/item?id=123";
    const chatUrl = "https://www.goofish.com/im?itemId=123&conversationId=c1";
    let now = 1_000_000;
    let inputValue = "";
    let readCount = 0;
    const itemPage = {
      label: "p2",
      goto: async () => undefined,
      waitForFunction: async () => true,
      url: async () => itemUrl,
      click: async () => ({ popups: [{ label: "popup-1" }] }),
      evaluate: async (fn: (arg?: unknown) => unknown, arg?: unknown) => {
        const source = String(fn);
        if (source.includes("item-user-container")) {
          return { sellerId: "seller-1", sellerName: "卖家" };
        }
        if (source.includes("document.title")) {
          return { url: itemUrl, title: "商品", text: "" };
        }
        if (arg === '[class*="item-main-info--"]') {
          return true;
        }
        return false;
      },
    };
    const chatPage = {
      label: "popup-1",
      url: async () => chatUrl,
      waitForFunction: async () => true,
      fill: async (_selector: string, value: string) => {
        inputValue = value;
      },
      click: async () => {
        inputValue = "";
        return {};
      },
      waitForTimeout: async () => {
        now += 25000;
      },
      evaluate: async (fn: (arg?: unknown) => unknown, arg?: unknown) => {
        const source = String(fn);
        if (source.includes("goofishHost")) {
          return { allowed: true, match: true, conflict: false };
        }
        if (source.includes("data-xianyu-chat-input")) {
          return { kind: "textarea", count: 1 };
        }
        if (source.includes("args.candidates")) {
          readCount += 1;
          return {
            url: chatUrl,
            title: "聊天",
            blocked: false,
            missing: false,
            input: { kind: "textarea", count: 1, value: inputValue },
            messages: readCount === 1 ? baselineMessages : afterMessages,
          };
        }
        if (source.includes("__xianyuNetHooked")) {
          return undefined;
        }
        if (source.includes("__xianyuNetCapture")) {
          return [];
        }
        if (arg === '[data-xianyu-chat-input="1"]' || source.includes("document.querySelector(selector)")) {
          return inputValue;
        }
        return undefined;
      },
    };
    const task = {
      page: () => chatPage,
      pages: async () => [],
      tabs: async () => [],
      adopt: async (candidate: unknown) => candidate,
    };
    const run = new Function(
      "getPage",
      "task",
      "Date",
      `return (async () => {\n${script}\n})();`,
    ) as (
      getPage: (label: string) => unknown,
      task: unknown,
      date: unknown,
    ) => Promise<{ status: string; data?: { messageAppeared?: boolean; messageId?: string | null; inputCleared?: boolean }; detail?: unknown }>;
    const fakeDate = { now: () => now };
    return await run(async () => itemPage, task, fakeDate);
  };

  const repeatedSameText = await runScenario(
    [{ sender: "me", text: "你好", time: "10:00" }],
    [
      { sender: "me", text: "你好", time: "10:00" },
      { sender: "me", text: "你好", time: "10:01" },
    ],
  );
  assert.equal(repeatedSameText.status, "ok");
  assert.equal(repeatedSameText.data?.inputCleared, true);
  assert.equal(repeatedSameText.data?.messageAppeared, true);

  const repeatedWithIds = await runScenario(
    [{ sender: "me", text: "你好", time: "10:00", messageId: "m1" }],
    [
      { sender: "me", text: "你好", time: "10:00", messageId: "m1" },
      { sender: "me", text: "你好", time: "10:01", messageId: "m2" },
    ],
  );
  assert.equal(repeatedWithIds.status, "ok");
  assert.equal(repeatedWithIds.data?.messageId, "m2");

  const staleSameText = await runScenario(
    [{ sender: "me", text: "你好", time: "10:00" }],
    [{ sender: "me", text: "你好", time: "10:00" }],
  );
  assert.equal(staleSameText.status, "unconfirmed");
  assert.equal(staleSameText.detail instanceof Object, true);
  assert.deepEqual(staleSameText.detail, { inputCleared: true, messageAppeared: false });

  const sellerSameText = await runScenario(
    [{ sender: "seller", text: "在的", time: "10:00" }],
    [
      { sender: "seller", text: "在的", time: "10:00" },
      { sender: "seller", text: "你好", time: "10:01" },
    ],
  );
  assert.equal(sellerSameText.status, "unconfirmed");
  assert.deepEqual(sellerSameText.detail, { inputCleared: true, messageAppeared: false });

  const disjoint = await runScenario(
    [{ sender: "seller", text: "在的", time: "10:00" }],
    [{ sender: "me", text: "你好", time: "10:01" }],
  );
  assert.equal(disjoint.status, "unconfirmed");
  assert.deepEqual(disjoint.detail, { inputCleared: true, messageAppeared: false });
});

test("buildChatSendScript rejects empty text and empty item ids", () => {
  assert.throws(() => buildChatSendScript("1", "   "), /non-empty/);
  assert.throws(() => buildChatSendScript("1", ""), /non-empty/);
  assert.throws(() => buildChatSendScript("", "你好"), /item id/);
});

import assert from "node:assert/strict";
import test from "node:test";
import type { BrowserSession } from "../src/ego/browser.js";
import { XianyuError } from "../src/xianyu/errors.js";
import type { RawItemDetail } from "../src/xianyu/item.js";
import type { RawSearchCard, RawSearchPage } from "../src/xianyu/search.js";
import { XianyuService } from "../src/xianyu/service.js";

class FakeBrowser {
  readonly scripts: string[] = [];
  readonly timeouts: Array<number | undefined> = [];
  readonly lanes: Array<string | undefined> = [];
  private readonly responder: (script: string) => unknown;

  constructor(responder: (script: string) => unknown) {
    this.responder = responder;
  }

  async execute<T>(script: string, timeoutMs?: number, lane?: string): Promise<T> {
    this.scripts.push(script);
    this.timeouts.push(timeoutMs);
    this.lanes.push(lane);
    return (await this.responder(script)) as T;
  }
}

function serviceWith(responder: (script: string) => unknown): {
  service: XianyuService;
  browser: FakeBrowser;
} {
  const browser = new FakeBrowser(responder);
  return { service: new XianyuService(browser as unknown as BrowserSession), browser };
}

function hasCode(code: string): (error: unknown) => boolean {
  return (error) => error instanceof XianyuError && error.code === code;
}

const card: RawSearchCard = {
  href: "https://www.goofish.com/item?id=1105734147730&categoryId=126862528",
  titleAttr: "vivo iQOO 11 Pro",
  titleText: "vivo iQOO 11 Pro",
  price: { sign: "¥", number: "699", decimal: "", text: "¥699" },
  notes: [{ text: "2人想要", title: "2人想要", strikeThrough: false }],
  sellerText: "广东",
  sellerLabels: ["卖家信用极好"],
  imageSrc: null,
};

const searchPage: RawSearchPage = {
  status: "ok",
  requestedPage: 2,
  reachedPage: 2,
  totalPages: 50,
  noResults: false,
  pageOutOfRange: false,
  cards: [card],
};

const itemDetail: RawItemDetail = {
  status: "ok",
  requestedId: "1107408813172",
  url: "https://www.goofish.com/item?id=1107408813172",
  documentTitle: "Switch 健身环大冒险 卡带有包装_闲鱼",
  price: { symbol: "¥", number: "170", origin: "原价¥400", shipping: "包邮", fans: null },
  wantText: "3人想要",
  viewText: "92浏览",
  description: "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带",
  attributes: [{ name: "品牌", value: "Nintendo Switch" }],
  seller: {
    url: "https://www.goofish.com/personal?userId=3073438456",
    name: "奎桑提的神秘商店",
    labels: ["乐东", "34分钟前来过", "来闲鱼8年", "卖出102件宝贝", "好评率92%"],
  },
  images: ["https://img.alicdn.com/bao/uploaded/i2/3073438456/abc-0-xy_item.jpg_Q90.jpg_.webp"],
  services: ["担保交易"],
  discounts: [],
  directBuy: null,
  expandClicked: false,
  expandError: null,
};

test("search validates keyword, page and limit before touching the browser", async () => {
  const { service, browser } = serviceWith(() => {
    throw new Error("browser should not be called");
  });

  await assert.rejects(service.search({ keyword: "   " }), hasCode("invalid_keyword"));
  await assert.rejects(service.search({ keyword: "x".repeat(101) }), hasCode("invalid_keyword"));
  await assert.rejects(service.search({ keyword: "手机", page: 0 }), hasCode("invalid_page"));
  await assert.rejects(service.search({ keyword: "手机", page: 1.5 }), hasCode("invalid_page"));
  await assert.rejects(service.search({ keyword: "手机", page: 51 }), hasCode("invalid_page"));
  await assert.rejects(service.search({ keyword: "手机", limit: 0 }), hasCode("invalid_limit"));
  await assert.rejects(service.search({ keyword: "手机", limit: 31 }), hasCode("invalid_limit"));
  assert.equal(browser.scripts.length, 0);
});

test("search returns mapped items and remembers the requested page", async () => {
  const { service, browser } = serviceWith(() => searchPage);
  const result = await service.search({ keyword: "  手机  ", page: 2, limit: 20 });

  assert.equal(result.keyword, "手机");
  assert.equal(result.page, 2);
  assert.equal(result.pageSize, 20);
  assert.equal(result.totalPages, 50);
  assert.equal(result.count, 1);
  assert.equal(result.items[0].id, "1105734147730");
  assert.equal(result.items[0].price, 699);
  assert.equal(result.items[0].wantText, "2人想要");

  assert.equal(browser.scripts.length, 1);
  assert.match(browser.scripts[0], /getPage\("p1"\)/);
  assert.match(browser.scripts[0], /"keyword":"手机","page":2,"limit":20/);
  assert.equal(browser.timeouts[0], 53_000);
  assert.equal(browser.lanes[0], "p1");
});

test("search defaults to page 1 and 20 items", async () => {
  const { service, browser } = serviceWith(() => searchPage);
  const result = await service.search({ keyword: "手机" });
  assert.equal(result.pageSize, 20);
  assert.match(browser.scripts[0], /"keyword":"手机","page":1,"limit":20/);
  assert.equal(browser.timeouts[0], 45_000);
});

test("search reports pageSize from limit and allows the maximum page within the timeout cap", async () => {
  const { service, browser } = serviceWith(() => searchPage);
  const result = await service.search({ keyword: "手机", page: 50, limit: 30 });
  assert.equal(result.page, 50);
  assert.equal(result.pageSize, 30);
  assert.match(browser.scripts[0], /"keyword":"手机","page":50,"limit":30/);
  assert.equal(browser.timeouts[0], 300_000);
});

test("search slices parsed items to the limit", async () => {
  const cards = Array.from({ length: 4 }, (_, index) => ({
    ...card,
    href: `https://www.goofish.com/item?id=11057341477${index}`,
  }));
  const { service } = serviceWith(() => ({ ...searchPage, cards }));
  const result = await service.search({ keyword: "手机", limit: 2 });
  assert.equal(result.count, 2);
  assert.equal(result.items.length, 2);
});

test("search reports blocked and out-of-range pages with distinct codes", async () => {
  const blocked = serviceWith(() => ({ status: "blocked", reason: "login required" }));
  await assert.rejects(blocked.service.search({ keyword: "手机" }), hasCode("blocked"));

  const outOfRange = serviceWith(() => ({ ...searchPage, pageOutOfRange: true, cards: [] }));
  await assert.rejects(outOfRange.service.search({ keyword: "手机", page: 49 }), (error) => {
    return error instanceof XianyuError && error.code === "page_out_of_range";
  });
});

test("search rejects a page whose cards cannot be parsed", async () => {
  const { service } = serviceWith(() => ({
    ...searchPage,
    cards: [{ ...card, href: "https://example.com/not-an-item" }],
  }));
  await assert.rejects(service.search({ keyword: "手机" }), hasCode("parse_error"));
});

test("search maps browser failures to timeout or browser_error", async () => {
  const timeout = serviceWith(() => {
    throw new Error("Navigation timeout of 45000 ms exceeded");
  });
  await assert.rejects(timeout.service.search({ keyword: "手机" }), hasCode("timeout"));

  const failure = serviceWith(() => {
    throw new Error("boom");
  });
  await assert.rejects(failure.service.search({ keyword: "手机" }), hasCode("browser_error"));
});

test("getItem validates the id or url", async () => {
  const { service, browser } = serviceWith(() => itemDetail);

  await assert.rejects(service.getItem({ idOrUrl: "   " }), hasCode("invalid_item_id"));
  await assert.rejects(service.getItem({ idOrUrl: "hello" }), hasCode("invalid_item_id"));
  assert.equal(browser.scripts.length, 0);
});

test("getItem accepts ids and urls and returns the parsed detail", async () => {
  const { service, browser } = serviceWith(() => itemDetail);
  const result = await service.getItem({
    idOrUrl: "https://www.goofish.com/item?id=1107408813172&categoryId=1",
  });

  assert.equal(result.id, "1107408813172");
  assert.equal(result.title, "Switch 健身环大冒险 卡带有包装");
  assert.equal(result.priceMin, 170);
  assert.equal(result.priceMax, 170);
  assert.equal(result.seller.id, "3073438456");
  assert.equal(result.attributes.length, 1);
  assert.equal(result.images.length, 1);
  assert.match(result.fetchedAt, /^\d{4}-\d{2}-\d{2}T/);

  assert.equal(browser.scripts.length, 1);
  assert.match(browser.scripts[0], /getPage\("p2"\)/);
  assert.match(browser.scripts[0], /"id":"1107408813172"/);
  assert.equal(browser.timeouts[0], 60_000);
  assert.equal(browser.lanes[0], "p2");
});

test("getItem reports missing and blocked items", async () => {
  const missing = serviceWith(() => ({
    status: "missing",
    requestedId: "1107408813172",
    url: "https://www.goofish.com/item?id=1107408813172",
    documentTitle: "",
    reason: "item deleted or unavailable",
  }));
  await assert.rejects(missing.service.getItem({ idOrUrl: "1107408813172" }), hasCode("not_found"));

  const blocked = serviceWith(() => ({
    status: "blocked",
    requestedId: "1107408813172",
    url: "https://www.goofish.com/item?id=1107408813172",
    documentTitle: "",
    reason: "login required",
  }));
  await assert.rejects(blocked.service.getItem({ idOrUrl: "1107408813172" }), hasCode("blocked"));
});

test("getItem rejects unexpected browser payloads", async () => {
  const { service } = serviceWith(() => ({ status: "weird" }));
  await assert.rejects(service.getItem({ idOrUrl: "1107408813172" }), hasCode("parse_error"));
});

test("getItem wraps malformed detail payloads as parse_error", async () => {
  const { service } = serviceWith(() => ({
    status: "ok",
    requestedId: "1107408813172",
    url: "https://www.goofish.com/item?id=1107408813172",
    documentTitle: "",
  }));
  await assert.rejects(service.getItem({ idOrUrl: "1107408813172" }), hasCode("parse_error"));
});


test("getItemImages downloads selected images and preserves their original indexes", async () => {
  const urls = [
    "https://img.alicdn.com/bao/uploaded/i2/3073438456/1-0-xy_item.jpg",
    "https://img.alicdn.com/bao/uploaded/i2/3073438456/2-0-xy_item.jpg",
    "https://img.alicdn.com/bao/uploaded/i2/3073438456/3-0-xy_item.jpg",
  ];
  const browser = new FakeBrowser(() => ({ ...itemDetail, images: urls }));
  const requested: string[][] = [];
  const service = new XianyuService(browser as unknown as BrowserSession, async (input) => {
    requested.push([...input]);
    return input.map((url) => ({ url, mimeType: "image/jpeg", data: "aGVsbG8=", byteLength: 5 }));
  });

  const result = await service.getItemImages({ idOrUrl: itemDetail.requestedId, indexes: [3, 1] });

  assert.deepEqual(requested, [[urls[2], urls[0]]]);
  assert.equal(result.totalImages, 3);
  assert.equal(result.count, 2);
  assert.deepEqual(result.images.map((image) => image.index), [3, 1]);
  assert.equal(result.images[0].data, "aGVsbG8=");
});

test("getItemImages defaults to the first three images", async () => {
  const urls = Array.from(
    { length: 5 },
    (_, index) => `https://img.alicdn.com/bao/uploaded/i2/3073438456/${index + 1}-0-xy_item.jpg`,
  );
  const browser = new FakeBrowser(() => ({ ...itemDetail, images: urls }));
  const service = new XianyuService(browser as unknown as BrowserSession, async (input) => {
    return input.map((url) => ({ url, mimeType: "image/jpeg", data: "aGVsbG8=", byteLength: 5 }));
  });

  const result = await service.getItemImages({ idOrUrl: itemDetail.requestedId });

  assert.deepEqual(result.images.map((image) => image.index), [1, 2, 3]);
});

test("getItemImages validates indexes and missing images", async () => {
  const invalid = serviceWith(() => itemDetail);
  await assert.rejects(
    invalid.service.getItemImages({ idOrUrl: itemDetail.requestedId, indexes: [0] }),
    hasCode("invalid_image_index"),
  );
  await assert.rejects(
    invalid.service.getItemImages({ idOrUrl: itemDetail.requestedId, indexes: [2] }),
    hasCode("invalid_image_index"),
  );

  const empty = serviceWith(() => ({ ...itemDetail, images: [] }));
  await assert.rejects(
    empty.service.getItemImages({ idOrUrl: itemDetail.requestedId }),
    hasCode("images_not_found"),
  );
});

test("getItemImages maps downloader failures to image_download_error", async () => {
  const browser = new FakeBrowser(() => itemDetail);
  const service = new XianyuService(browser as unknown as BrowserSession, async () => {
    throw new Error("CDN unavailable");
  });

  await assert.rejects(
    service.getItemImages({ idOrUrl: itemDetail.requestedId }),
    hasCode("image_download_error"),
  );
});


const chatData = {
  sellerId: "3073438456",
  sellerName: "电脑外设供应商",
  conversationId: "chat-42",
  url: "https://www.goofish.com/im?conversationId=chat-42",
  messages: [
    { text: "你好，键盘还在吗？", sender: "me", time: "10:01" },
    { text: "在的", sender: "seller", time: "10:02" },
  ],
};

test("getChat validates the limit and returns parsed messages", async () => {
  const invalid = serviceWith(() => chatData);
  await assert.rejects(invalid.service.getChat({ idOrUrl: "1107408813172", limit: 0 }), hasCode("invalid_limit"));

  const { service, browser } = serviceWith(() => ({ status: "ok", requestedId: "1107408813172", data: chatData }));
  const result = await service.getChat({ idOrUrl: "1107408813172", limit: 10 });

  assert.equal(result.conversationId, "chat-42");
  assert.equal(result.sellerName, "电脑外设供应商");
  assert.deepEqual(result.messages, [
    { sender: "me", text: "你好，键盘还在吗？", time: "10:01" },
    { sender: "seller", text: "在的", time: "10:02" },
  ]);
  assert.match(browser.scripts[0], /"id":"1107408813172","limit":10/);
  assert.equal(browser.timeouts[0], 90_000);
  assert.equal(browser.lanes[0], "p2");
});

test("getChat uses an isolated watcher lane and forwards the saved conversation", async () => {
  const { service, browser } = serviceWith(() => ({ status: "ok", requestedId: "1107408813172", data: chatData }));
  await service.getChat(
    { idOrUrl: "1107408813172", limit: 50 },
    { pageLabel: "p4", conversationId: "chat-42" },
  );

  assert.equal(browser.lanes[0], "p4");
  assert.match(browser.scripts[0]!, /getPage\("p4"\)/);
  assert.match(browser.scripts[0]!, /"conversationId":"chat-42"/);
});

test("getChat reports blocked conversations", async () => {
  const { service } = serviceWith(() => ({
    status: "blocked",
    requestedId: "1107408813172",
    reason: "login required",
  }));
  await assert.rejects(service.getChat({ idOrUrl: "1107408813172" }), hasCode("blocked"));
});

test("sendChatMessage requires confirmation and a valid message before touching the browser", async () => {
  const { service, browser } = serviceWith(() => {
    throw new Error("browser should not be called");
  });

  await assert.rejects(
    service.sendChatMessage({ idOrUrl: "1107408813172", text: "你好", confirm: false }),
    hasCode("confirmation_required"),
  );
  await assert.rejects(
    service.sendChatMessage({ idOrUrl: "1107408813172", text: "   ", confirm: true }),
    hasCode("invalid_message"),
  );
  await assert.rejects(
    service.sendChatMessage({ idOrUrl: "1107408813172", text: "x".repeat(2001), confirm: true }),
    hasCode("invalid_message"),
  );
  assert.equal(browser.scripts.length, 0);
});

test("sendChatMessage returns the verified sent message", async () => {
  const { service, browser } = serviceWith(() => ({
    status: "ok",
    requestedId: "1107408813172",
    data: {
      ...chatData,
      sent: true,
      message: "你好，还在吗？",
      inputCleared: true,
      messageAppeared: true,
      deliveryStatus: "unread",
      messageId: "m-7",
      serverAck: { method: "POST", url: "/api/send", httpStatus: 200, ok: true, messageId: "srv-7", responseSnippet: null },
    },
  }));
  const result = await service.sendChatMessage({
    idOrUrl: "1107408813172",
    text: "你好，还在吗？",
    confirm: true,
  });

  assert.equal(result.sent, true);
  assert.equal(result.message, "你好，还在吗？");
  assert.equal(result.conversationId, "chat-42");
  assert.equal(result.receipt.basis, "dom+server");
  assert.equal(result.receipt.deliveryStatus, "unread");
  assert.equal(result.receipt.messageId, "m-7");
  assert.match(browser.scripts[0], /"text":"你好，还在吗？"/);
});

test("sendChatMessage maps unconfirmed sends to send_unconfirmed with detail", async () => {
  const { service } = serviceWith(() => ({
    status: "unconfirmed",
    requestedId: "1107408813172",
    reason: "input was not cleared after send",
    detail: { inputCleared: false, messageAppeared: true },
  }));

  await assert.rejects(
    service.sendChatMessage({ idOrUrl: "1107408813172", text: "你好", confirm: true }),
    (error) => {
      return (
        error instanceof XianyuError &&
        error.code === "send_unconfirmed" &&
        error.details?.inputCleared === false &&
        error.details?.messageAppeared === true
      );
    },
  );
});

test("getChat preserves message status and id from the browser payload", async () => {
  const { service } = serviceWith(() => ({
    status: "ok",
    requestedId: "1107408813172",
    data: {
      ...chatData,
      messages: [
        { text: "在的", sender: "seller", time: "10:02", status: "read", messageId: "mid-1" },
      ],
    },
  }));

  const result = await service.getChat({ idOrUrl: "1107408813172" });
  assert.deepEqual(result.messages, [
    { sender: "seller", text: "在的", time: "10:02", status: "read", messageId: "mid-1" },
  ]);
});

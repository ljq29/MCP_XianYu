import assert from "node:assert/strict";
import test from "node:test";
import {
  buildItemScript,
  classifySellerLabels,
  deriveItemTitle,
  normalizeDescription,
  parseItemDetail,
  selectItemImages,
  type RawItemDetail,
} from "../src/xianyu/item.js";

const IMAGE_BASE =
  "https://img.alicdn.com/bao/uploaded/i2/3073438456/O1CN01huKYCPSHPkH3thOC_!!4611686018427384568-0-xy_item.jpg";
const IMAGE_OTHER =
  "https://img.alicdn.com/bao/uploaded/i4/3073438456/O1CN01zRJuWzhkqBH2vHAO_!!4611686018427384568-0-xy_item.jpg";

function detail(overrides: Partial<RawItemDetail> = {}): RawItemDetail {
  return {
    status: "ok",
    requestedId: "1107408813172",
    url: "https://www.goofish.com/item?id=1107408813172",
    documentTitle: "Switch 健身环大冒险 卡带有包装_闲鱼",
    price: { symbol: "¥", number: "170", origin: "原价¥400", shipping: "包邮", fans: null },
    wantText: "3人想要",
    viewText: "92浏览",
    description:
      "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带 港版中文 功能正常 包邮\n\n任天堂 Switch《健身环大冒险》，个人闲置出。",
    attributes: [
      { name: "品牌", value: "Nintendo Switch" },
      { name: "游戏名称", value: "健身环大冒险" },
    ],
    seller: {
      url: "https://www.goofish.com/personal?userId=3073438456",
      name: "奎桑提的神秘商店",
      labels: ["乐东", "34分钟前来过", "来闲鱼8年", "卖出102件宝贝", "好评率92%"],
    },
    images: [
      `${IMAGE_BASE}_220x10000Q90.jpg_.webp`,
      `${IMAGE_BASE}_Q90.jpg_.webp`,
      `${IMAGE_OTHER}_790x10000Q90.jpg_.webp`,
    ],
    services: ["担保交易"],
    discounts: [],
    directBuy: null,
    expandClicked: false,
    expandError: null,
    ...overrides,
  };
}

test("selectItemImages prefers the largest variant and drops duplicates and icons", () => {
  const images = selectItemImages([
    `${IMAGE_BASE}_220x10000Q90.jpg_.webp`,
    `${IMAGE_BASE}_790x10000Q90.jpg_.webp`,
    `${IMAGE_BASE}_Q90.jpg_.webp`,
    `${IMAGE_BASE}_220x10000Q90.jpg_.webp`,
    `${IMAGE_OTHER}_790x10000Q90.jpg_.webp`,
    `${IMAGE_OTHER}_Q90.jpg_.webp`,
    "//img.alicdn.com/bao/uploaded/i4/O1CN01d30jqI1yegIjj7ows_!!0-fleamarket.jpg_110x10000Q90.jpg_.webp",
    "https://gw.alicdn.com/imgextra/i1/abc-2-tps-84-60.png",
  ]);

  assert.deepEqual(images, [`${IMAGE_BASE}_Q90.jpg_.webp`, `${IMAGE_OTHER}_Q90.jpg_.webp`]);
});

test("selectItemImages falls back to the widest resized variant", () => {
  assert.deepEqual(selectItemImages([`${IMAGE_BASE}_220x10000Q90.jpg_.webp`, `${IMAGE_BASE}_790x10000Q90.jpg_.webp`]), [
    `${IMAGE_BASE}_790x10000Q90.jpg_.webp`,
  ]);
});

test("normalizeDescription keeps the full text and drops a trailing expand toggle", () => {
  assert.equal(normalizeDescription("标题\n正文  \n展开"), "标题\n正文");
  assert.equal(normalizeDescription("标题\r\n正文"), "标题\n正文");
  assert.equal(normalizeDescription("   "), null);
  assert.equal(normalizeDescription(null), null);
});

test("deriveItemTitle uses the first description line and falls back to the document title", () => {
  assert.equal(deriveItemTitle("Switch 健身环大冒险\n原装健身环", "ignored_闲鱼"), "Switch 健身环大冒险");
  assert.equal(deriveItemTitle(null, "Switch 健身环大冒险_闲鱼"), "Switch 健身环大冒险");
  assert.equal(deriveItemTitle(null, "闲鱼 - 闲不住？上闲鱼！"), "");
  assert.equal(deriveItemTitle(null, null), "");
});

test("classifySellerLabels splits profile labels by meaning", () => {
  assert.deepEqual(
    classifySellerLabels(["乐东", "34分钟前来过", "来闲鱼8年", "卖出102件宝贝", "好评率92%"]),
    {
      location: "乐东",
      lastActive: "34分钟前来过",
      accountAge: "来闲鱼8年",
      soldText: "卖出102件宝贝",
      ratingText: "好评率92%",
    },
  );
  assert.deepEqual(classifySellerLabels(["卖家信用极好", "刚刚擦亮"]), {
    location: null,
    lastActive: "刚刚擦亮",
    accountAge: null,
    soldText: null,
    ratingText: null,
  });
});

test("parseItemDetail maps every detail field", () => {
  const result = parseItemDetail(detail(), "2026-12-13T00:00:00.000Z");

  assert.equal(result.id, "1107408813172");
  assert.equal(result.url, "https://www.goofish.com/item?id=1107408813172");
  assert.equal(result.title, "Switch 健身环大冒险 卡带有包装");
  assert.equal(
    result.description,
    "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带 港版中文 功能正常 包邮\n\n任天堂 Switch《健身环大冒险》，个人闲置出。",
  );
  assert.equal(result.priceText, "¥170");
  assert.equal(result.priceMin, 170);
  assert.equal(result.priceMax, 170);
  assert.equal(result.shippingText, "包邮");
  assert.deepEqual(result.promotions, ["原价¥400"]);
  assert.deepEqual(result.services, ["担保交易"]);
  assert.equal(result.wantText, "3人想要");
  assert.equal(result.viewText, "92浏览");
  assert.deepEqual(result.seller, {
    id: "3073438456",
    name: "奎桑提的神秘商店",
    url: "https://www.goofish.com/personal?userId=3073438456",
    location: "乐东",
    lastActive: "34分钟前来过",
    accountAge: "来闲鱼8年",
    soldText: "卖出102件宝贝",
    ratingText: "好评率92%",
  });
  assert.deepEqual(result.attributes, [
    { name: "品牌", value: "Nintendo Switch" },
    { name: "游戏名称", value: "健身环大冒险" },
  ]);
  assert.equal(result.images.length, 2);
  assert.equal(result.fetchedAt, "2026-12-13T00:00:00.000Z");
  assert.deepEqual(result.warnings, []);
});

test("parseItemDetail reports missing non-critical fields", () => {
  const result = parseItemDetail(
    detail({
      price: null,
      wantText: null,
      viewText: null,
      description: null,
      attributes: [],
      seller: null,
      images: [],
      services: [],
      discounts: [],
      directBuy: null,
    }),
    "2026-12-13T00:00:00.000Z",
  );

  assert.equal(result.priceText, null);
  assert.equal(result.priceMin, null);
  assert.equal(result.priceMax, null);
  assert.equal(result.description, "");
  assert.equal(result.title, "Switch 健身环大冒险 卡带有包装");
  assert.equal(result.seller.id, null);
  for (const expected of [
    "price: not found",
    "description: not found",
    "seller: not found",
    "attributes: not found",
    "images: not found",
    "shipping: not found",
    "wants: not found",
    "views: not found",
  ]) {
    assert.ok(result.warnings.includes(expected), `missing warning: ${expected}`);
  }
});

test("parseItemDetail surfaces alternate prices and expand failures", () => {
  const result = parseItemDetail(
    detail({
      price: { symbol: "¥", number: "0.01", origin: "原价¥199", shipping: "包邮", fans: "2人小刀价" },
      discounts: ["闲鱼币大额抵0.01元"],
      directBuy: "直接买 ￥1.30",
      expandError: "Timeout 3000ms exceeded",
    }),
    "2026-12-13T00:00:00.000Z",
  );

  assert.deepEqual(result.promotions, ["2人小刀价", "闲鱼币大额抵0.01元", "直接买 ￥1.30", "原价¥199"]);
  assert.ok(result.warnings.some((warning) => warning.startsWith("price: page also shows")));
  assert.ok(result.warnings.some((warning) => warning.startsWith("description: expand click failed")));
});

test("buildItemScript embeds the id and uses the p2 page", () => {
  const script = buildItemScript("1107408813172");
  assert.match(script, /getPage\("p2"\)/);
  assert.match(script, /const INPUT = \{"id":"1107408813172"\};/);
  assert.match(script, /item-main-info--/);
  assert.match(script, /notLoginContainer--/);
  assert.match(script, /text="展开"/);
  assert.equal(/\$\{/.test(script), false);
});

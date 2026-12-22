import assert from "node:assert/strict";
import test from "node:test";
import {
  buildSearchScript,
  buildSearchUrl,
  canonicalItemUrl,
  extractItemId,
  formatPriceText,
  isItemImageUrl,
  MAX_SEARCH_PAGE,
  normalizeImageUrl,
  parsePriceRange,
  parseSearchCards,
  parseSearchIndicator,
  searchImageUrl,
  type RawSearchCard,
} from "../src/xianyu/search.js";

function card(overrides: Partial<RawSearchCard> = {}): RawSearchCard {
  return {
    href: "https://www.goofish.com/item?id=1105734147730&categoryId=126862528",
    titleAttr: "vivo iQOO 11 Pro 12G+256G 传奇版",
    titleText: "vivo iQOO 11 Pro 12G+256G 传奇版",
    price: { sign: "¥", number: "699", decimal: "", text: "¥699" },
    notes: [{ text: "2人想要", title: "2人想要", strikeThrough: false }],
    sellerText: "广东",
    sellerLabels: ["卖家信用极好"],
    imageSrc:
      "//img.alicdn.com/bao/uploaded/i4/1076414126/O1CN01dr3hyt3irxI2BxV2_!!4611686018427381422-0-xy_item.jpg_450x10000Q90.jpg_.webp",
    ...overrides,
  };
}

test("extractItemId accepts ids, item urls and mobile urls", () => {
  assert.equal(extractItemId("1105734147730"), "1105734147730");
  assert.equal(extractItemId("https://www.goofish.com/item?id=1105734147730&categoryId=1"), "1105734147730");
  assert.equal(extractItemId("https://m.goofish.com/item?id=1105734147730"), "1105734147730");
  assert.equal(extractItemId("  https://www.goofish.com/item?id=42  "), "42");
  assert.equal(extractItemId("https://www.goofish.com/item?id=abc"), null);
  assert.equal(extractItemId("not an item"), null);
  assert.equal(extractItemId(""), null);
});

test("buildSearchUrl and canonicalItemUrl produce stable urls", () => {
  assert.equal(buildSearchUrl("机械键盘 87键"), "https://www.goofish.com/search?q=%E6%9C%BA%E6%A2%B0%E9%94%AE%E7%9B%98%2087%E9%94%AE");
  assert.equal(canonicalItemUrl("1105734147730"), "https://www.goofish.com/item?id=1105734147730");
});

test("price text formats sign, integer and decimal parts", () => {
  assert.equal(formatPriceText({ sign: "¥", number: "699", decimal: "" }), "¥699");
  assert.equal(formatPriceText({ sign: "¥", number: "1", decimal: ".68" }), "¥1.68");
  assert.equal(formatPriceText({ sign: "￥", number: "9", decimal: "99" }), "¥9.99");
  assert.equal(formatPriceText({ sign: "", number: "1 .68", decimal: "" }), "¥1.68");
  assert.equal(formatPriceText({ sign: "¥", number: "¥699", decimal: "" }), "¥699");
  assert.equal(formatPriceText({ sign: "¥", number: "", decimal: "" }), null);
  assert.equal(formatPriceText(null), null);
});

test("parsePriceRange handles single prices, ranges and 万", () => {
  assert.deepEqual(parsePriceRange("¥170"), { min: 170, max: 170 });
  assert.deepEqual(parsePriceRange("¥1,299.00"), { min: 1299, max: 1299 });
  assert.deepEqual(parsePriceRange("¥100-200"), { min: 100, max: 200 });
  assert.deepEqual(parsePriceRange("¥100~200"), { min: 100, max: 200 });
  assert.deepEqual(parsePriceRange("¥1.2万"), { min: 12000, max: 12000 });
  assert.deepEqual(parsePriceRange("¥170 原价¥400"), { min: 170, max: 170 });
  assert.deepEqual(parsePriceRange("面议"), { min: null, max: null });
  assert.deepEqual(parsePriceRange(""), { min: null, max: null });
});

test("parseSearchIndicator reads the pagination label", () => {
  assert.deepEqual(parseSearchIndicator("2/50"), { page: 2, totalPages: 50 });
  assert.deepEqual(parseSearchIndicator(" 1 / 3 "), { page: 1, totalPages: 3 });
  assert.equal(parseSearchIndicator(""), null);
  assert.equal(parseSearchIndicator("1 of 50"), null);
});

test("image helpers normalize urls and drop interface icons", () => {
  assert.equal(
    normalizeImageUrl("//img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_220x10000Q90.jpg_.webp"),
    "https://img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_220x10000Q90.jpg_.webp",
  );
  assert.equal(normalizeImageUrl("data:image/png;base64,abc"), null);
  assert.equal(
    isItemImageUrl("https://img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_Q90.jpg_.webp"),
    true,
  );
  assert.equal(
    isItemImageUrl("https://img.alicdn.com/bao/uploaded/i4/abc_!!0-fleamarket.jpg_110x10000Q90.jpg_.webp"),
    false,
  );
  assert.equal(
    isItemImageUrl("https://gw.alicdn.com/imgextra/i1/abc-2-tps-84-60.png"),
    false,
  );
  assert.equal(
    searchImageUrl("https://img.alicdn.com/imgextra/i4/O1CN01CYtPWu1MUBqQAUK9D_!!6000000001437-2-tps-2-2.png"),
    null,
  );
});

test("parseSearchCards maps card fields and removes duplicates", () => {
  const decimalCard = card({
    href: "https://www.goofish.com/item?id=1081419381405&categoryId=0",
    titleAttr: "全套数学综艺视频，假期小学生提升思维必备！",
    titleText: "全套数学综艺视频，假期小学生提升思维必备！",
    price: { sign: "¥", number: "1", decimal: ".30", text: "¥1.30" },
    notes: [{ text: "¥199", title: "¥199", strikeThrough: true }],
    sellerText: null,
    sellerLabels: [],
    imageSrc: "https://gw.alicdn.com/imgextra/i4/placeholder-2-tps-2-2.png",
  });

  const items = parseSearchCards([card(), decimalCard, card()]);
  assert.equal(items.length, 2);

  const first = items[0];
  assert.equal(first.id, "1105734147730");
  assert.equal(first.url, "https://www.goofish.com/item?id=1105734147730");
  assert.equal(first.categoryId, "126862528");
  assert.equal(first.title, "vivo iQOO 11 Pro 12G+256G 传奇版");
  assert.equal(first.summary, "vivo iQOO 11 Pro 12G+256G 传奇版");
  assert.equal(first.priceText, "¥699");
  assert.equal(first.price, 699);
  assert.equal(first.originalPrice, null);
  assert.equal(first.wantText, "2人想要");
  assert.equal(first.location, "广东");
  assert.deepEqual(first.sellerLabels, ["卖家信用极好"]);
  assert.equal(
    first.imageUrl,
    "https://img.alicdn.com/bao/uploaded/i4/1076414126/O1CN01dr3hyt3irxI2BxV2_!!4611686018427381422-0-xy_item.jpg_450x10000Q90.jpg_.webp",
  );

  const second = items[1];
  assert.equal(second.priceText, "¥1.30");
  assert.equal(second.price, 1.3);
  assert.equal(second.originalPrice, 199);
  assert.equal(second.location, null);
  assert.equal(second.imageUrl, null);
  assert.equal(second.categoryId, "0");
});

test("parseSearchCards keeps title and summary even when only one source exists", () => {
  const items = parseSearchCards([
    card({ titleAttr: null, titleText: "  折行标题\n第二行  " }),
    card({ href: "https://www.goofish.com/item?id=777", titleAttr: "  只有属性标题  ", titleText: null }),
  ]);
  assert.equal(items[0].title, "折行标题 第二行");
  assert.equal(items[0].summary, "折行标题 第二行");
  assert.equal(items[1].title, "只有属性标题");
  assert.equal(items[1].summary, "只有属性标题");
});

test("buildSearchScript embeds the input and uses the p1 page", () => {
  const script = buildSearchScript({ keyword: '手机 "x" \\ ok', page: 3, limit: 100 });
  assert.match(script, /getPage\("p1"\)/);
  assert.match(script, /const INPUT = \{"keyword":"手机 \\"x\\" \\\\ ok","page":3,"limit":100\};/);
  assert.match(script, /search-page-tiny-arrow-right--/);
  assert.match(script, /empty-feed-container--/);
  assert.equal(/\$\{/.test(script), false);
});

test("buildSearchScript only reads the requested page and slices to limit", () => {
  const script = buildSearchScript({ keyword: "手机", page: 1, limit: 5 });
  assert.doesNotMatch(script, /cards\.concat/);
  assert.doesNotMatch(script, /while\s*\(cards\.length\s*<\s*INPUT\.limit/);
  assert.match(script, /cards: cards\.slice\(0, INPUT\.limit\)/);
  assert.equal(MAX_SEARCH_PAGE, 50);
});

import assert from "node:assert/strict";
import test from "node:test";
import {
  buildSkuScript,
  parseSkuData,
  type RawSkuData,
} from "../src/xianyu/sku.js";

const FETCHED_AT = "2026-12-13T00:00:00.000Z";

function skuData(overrides: Partial<RawSkuData> = {}): RawSkuData {
  return {
    specificationInfoList: [
      {
        specificationId: "-1",
        specificationName: "颜色",
        specificationList: [
          { id: "-1:-33", value: "黑红拼色", canSelected: "true", selected: "true" },
          { id: "-1:-1", value: "黑色", canSelected: "true", selected: "false" },
          { id: "-1:-2", value: "白色", canSelected: "false", selected: "false" },
        ],
      },
      {
        specificationId: "-2",
        specificationName: "轴体",
        specificationList: [
          { id: "-2:-4", value: "红轴", canSelected: "true", selected: "true" },
          { id: "-2:-3", value: "茶轴", canSelected: "true", selected: "false" },
        ],
      },
    ],
    skuInfoDetails: {
      "-1:-33#-2:-4": {
        skuId: "6162190488838",
        skuPrice: "89.00",
        quantity: "5",
        soldOut: "false",
        skuPicUrl: "https://img.alicdn.com/bao/uploaded/i1/example.jpg",
      },
      "-1:-1#-2:-3": {
        skuId: "6162190488839",
        skuPrice: "119.00",
        quantity: "0",
        soldOut: "true",
        skuPicUrl: "",
      },
    },
    selectedSkuData: {
      selectedPath: "-1:-33#-2:-4",
      skuId: "6162190488838",
    },
    skuItem: {
      minSkuPrice: "89.00",
      maxSkuPrice: "119.00",
    },
    ...overrides,
  };
}

test("parseSkuData maps specifications and variants in source order", () => {
  const result = parseSkuData("1100375123917", skuData(), FETCHED_AT);

  assert.equal(result.id, "1100375123917");
  assert.equal(result.url, "https://www.goofish.com/item?id=1100375123917");
  assert.equal(result.fetchedAt, FETCHED_AT);
  assert.equal(result.hasSku, true);
  assert.equal(result.selectedSkuId, "6162190488838");

  assert.deepEqual(result.specifications, [
    {
      id: "-1",
      name: "颜色",
      options: [
        { id: "-1:-33", value: "黑红拼色", selectable: true, selected: true },
        { id: "-1:-1", value: "黑色", selectable: true, selected: false },
        { id: "-1:-2", value: "白色", selectable: false, selected: false },
      ],
    },
    {
      id: "-2",
      name: "轴体",
      options: [
        { id: "-2:-4", value: "红轴", selectable: true, selected: true },
        { id: "-2:-3", value: "茶轴", selectable: true, selected: false },
      ],
    },
  ]);

  assert.deepEqual(
    result.variants.map((variant) => variant.path),
    ["-1:-33#-2:-4", "-1:-1#-2:-3"],
  );

  assert.deepEqual(result.variants[0], {
    id: "6162190488838",
    path: "-1:-33#-2:-4",
    specifications: [
      { name: "颜色", value: "黑红拼色" },
      { name: "轴体", value: "红轴" },
    ],
    price: 89,
    priceText: "¥89.00",
    quantity: 5,
    soldOut: false,
    imageUrl: "https://img.alicdn.com/bao/uploaded/i1/example.jpg",
  });

  assert.deepEqual(result.variants[1], {
    id: "6162190488839",
    path: "-1:-1#-2:-3",
    specifications: [
      { name: "颜色", value: "黑色" },
      { name: "轴体", value: "茶轴" },
    ],
    price: 119,
    priceText: "¥119.00",
    quantity: 0,
    soldOut: true,
    imageUrl: null,
  });

  assert.equal(result.priceMin, 89);
  assert.equal(result.priceMax, 119);
  assert.equal(result.priceText, "¥89.00-119.00");
});

test("parseSkuData handles an item without SKU data", () => {
  const result = parseSkuData("424242", {}, FETCHED_AT);

  assert.equal(result.id, "424242");
  assert.equal(result.url, "https://www.goofish.com/item?id=424242");
  assert.equal(result.hasSku, false);
  assert.equal(result.selectedSkuId, null);
  assert.equal(result.priceText, null);
  assert.equal(result.priceMin, null);
  assert.equal(result.priceMax, null);
  assert.deepEqual(result.specifications, []);
  assert.deepEqual(result.variants, []);
});

test("parseSkuData reports specifications without variants as no SKU", () => {
  const data = skuData({ skuInfoDetails: {}, selectedSkuData: null, skuItem: null });
  const result = parseSkuData("1", data, FETCHED_AT);

  assert.equal(result.hasSku, false);
  assert.equal(result.specifications.length, 2);
  assert.deepEqual(result.variants, []);
  assert.equal(result.priceText, null);
});

test("parseSkuData derives price range from variants when skuItem is missing", () => {
  const result = parseSkuData("2", skuData({ skuItem: null }), FETCHED_AT);

  assert.equal(result.priceMin, 89);
  assert.equal(result.priceMax, 119);
  assert.equal(result.priceText, "¥89.00-119.00");
});

test("parseSkuData renders a single price when all variants cost the same", () => {
  const data = skuData({
    skuInfoDetails: {
      "-1:-33#-2:-4": { skuId: "1001", skuPrice: "89.00", quantity: "5", soldOut: "false" },
      "-1:-1#-2:-3": { skuId: "1002", skuPrice: "89.00", quantity: "2", soldOut: "false" },
    },
    selectedSkuData: null,
    skuItem: null,
  });
  const result = parseSkuData("3", data, FETCHED_AT);

  assert.equal(result.priceMin, 89);
  assert.equal(result.priceMax, 89);
  assert.equal(result.priceText, "¥89.00");
  assert.equal(result.selectedSkuId, null);
  assert.equal(result.variants[0]?.soldOut, false);
});

test("parseSkuData normalizes invalid price, quantity, and image values", () => {
  const data = skuData({
    skuInfoDetails: {
      "-1:-33#-2:-4": {
        skuId: "2001",
        skuPrice: "not-a-price",
        quantity: "",
        soldOut: "false",
        skuPicUrl: "   ",
      },
    },
    selectedSkuData: null,
    skuItem: null,
  });
  const result = parseSkuData("4", data, FETCHED_AT);

  assert.equal(result.variants.length, 1);
  assert.equal(result.variants[0]?.price, null);
  assert.equal(result.variants[0]?.priceText, null);
  assert.equal(result.variants[0]?.quantity, null);
  assert.equal(result.variants[0]?.imageUrl, null);
  assert.equal(result.variants[0]?.soldOut, false);
  assert.equal(result.priceMin, null);
  assert.equal(result.priceMax, null);
  assert.equal(result.priceText, null);
});

test("parseSkuData accepts boolean and string soldOut values", () => {
  const data = skuData({
    skuInfoDetails: {
      "-1:-33#-2:-4": { skuId: "3001", skuPrice: "89", quantity: "1", soldOut: true },
      "-1:-1#-2:-3": { skuId: "3002", skuPrice: "90", quantity: "1", soldOut: "true" },
      "-1:-2#-2:-3": { skuId: "3003", skuPrice: "91", quantity: "1", soldOut: "0" },
    },
  });
  const result = parseSkuData("5", data, FETCHED_AT);

  assert.deepEqual(
    result.variants.map((variant) => variant.soldOut),
    [true, true, false],
  );
});

test("parseSkuData throws when a variant path cannot be mapped", () => {
  const data = skuData({
    skuInfoDetails: {
      "-9:-99#-2:-4": {
        skuId: "4001",
        skuPrice: "89.00",
        quantity: "1",
        soldOut: "false",
      },
    },
    selectedSkuData: null,
    skuItem: null,
  });

  assert.throws(
    () => parseSkuData("6", data, FETCHED_AT),
    /Cannot map SKU path "-9:-99#-2:-4": unknown option id "-9:-99"/,
  );
});

test("parseSkuData throws when a variant path omits a specification", () => {
  const data = skuData({
    skuInfoDetails: {
      "-1:-33": { skuId: "5001", skuPrice: "89.00", quantity: "1", soldOut: "false" },
    },
    selectedSkuData: null,
    skuItem: null,
  });

  assert.throws(
    () => parseSkuData("7", data, FETCHED_AT),
    /expected 2 specification values, got 1/,
  );
});

test("buildSkuScript reads the order render response on p3 without submitting", () => {
  const script = buildSkuScript("1100375123917");

  assert.match(script, /getPage\("p3"\)/);
  assert.match(script, /mtop\.taobao\.idle\.trade\.order\.render/);
  assert.match(script, /Network\.enable/);
  assert.match(script, /Network\.getResponseBody/);
  assert.match(script, /base64Encoded/);
  assert.match(script, /create-order\?itemId=/);

  for (const key of [
    "specificationInfoList",
    "skuInfoDetails",
    "selectedSkuData",
    "skuItem",
  ]) {
    assert.ok(script.includes(key), `script should reference ${key}`);
  }

  assert.equal(script.includes("确认购买"), false);
  assert.equal(/page\.click|提交订单|立即购买/.test(script), false);
  assert.equal(/收货地址|手机号|address|phone|mobile/i.test(script), false);
  assert.equal(script.includes("console.log"), false);
  assert.equal(script.includes("${"), false);
  assert.match(script, /const INPUT = \{"id":"1100375123917"\};/);
});

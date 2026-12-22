import assert from "node:assert/strict";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import type { CallToolResult } from "@modelcontextprotocol/sdk/types.js";
import type { ItemSkuResult } from "../src/xianyu/sku.js";
import type { ItemDetail, ItemImagesResult, SearchResult } from "../src/xianyu/types.js";

const SKU_TEST_ITEM_ID = "1100375123917";
const url = process.env.XIANYU_MCP_URL || "http://127.0.0.1:8788/mcp";
const token = process.env.XIANYU_MCP_TOKEN;
if (!token) {
  throw new Error("XIANYU_MCP_TOKEN is required for the live test");
}

const client = new Client({ name: "xianyu-live-test", version: "0.1.0" });
const transport = new StreamableHTTPClientTransport(new URL(url), {
  requestInit: { headers: { Authorization: `Bearer ${token}` } },
});
await client.connect(transport);

function payload<T>(value: unknown): T {
  const result = value as CallToolResult;
  assert.notEqual(result.isError, true, JSON.stringify(result.content));
  if (result.structuredContent) {
    return result.structuredContent as T;
  }
  const text = result.content.find((part) => part.type === "text");
  assert.ok(text && text.type === "text");
  return JSON.parse(text.text) as T;
}

try {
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

  const firstPage = payload<SearchResult>(await client.callTool({
    name: "xianyu_search",
    arguments: { keyword: "机械键盘", page: 1, limit: 5 },
  }));
  assert.equal(firstPage.items.length, 5);
  assert.ok(firstPage.items.every((item) => item.id && item.url && item.title));

  const secondPage = payload<SearchResult>(await client.callTool({
    name: "xianyu_search",
    arguments: { keyword: "机械键盘", page: 2, limit: 5 },
  }));
  assert.equal(secondPage.page, 2);
  assert.equal(secondPage.items.length, 5);
  assert.ok(firstPage.items.every((item) => !secondPage.items.some((other) => other.id === item.id)));

  const selected = firstPage.items[0];
  const byId = payload<ItemDetail>(await client.callTool({
    name: "xianyu_get_item",
    arguments: { idOrUrl: selected.id },
  }));
  assert.equal(byId.id, selected.id);
  assert.ok(byId.title.length > 0);
  assert.ok(byId.description.length >= byId.title.length);
  assert.ok(!byId.description.startsWith("满足条件时，买家可退货且运费由卖家承担"));
  assert.ok(byId.images.length > 0);
  assert.ok(byId.seller.name);

  const byUrl = payload<ItemDetail>(await client.callTool({
    name: "xianyu_get_item",
    arguments: { idOrUrl: selected.url },
  }));
  assert.equal(byUrl.id, byId.id);
  assert.equal(byUrl.description, byId.description);

  const skus = payload<ItemSkuResult>(await client.callTool({
    name: "xianyu_get_item_skus",
    arguments: { idOrUrl: SKU_TEST_ITEM_ID },
  }));
  assert.equal(skus.id, SKU_TEST_ITEM_ID);
  assert.equal(skus.hasSku, true);
  assert.ok(skus.specifications.some((specification) => specification.name === "颜色"));
  assert.ok(skus.specifications.some((specification) => specification.name === "轴体"));
  assert.ok(skus.variants.length > 0);
  assert.ok(skus.variants.every((variant) => variant.id && variant.priceText && variant.specifications.length === 2));
  assert.ok(skus.variants.some((variant) => variant.quantity !== null && variant.quantity > 0));

  const imageResult = await client.callTool({
    name: "xianyu_get_item_images",
    arguments: { idOrUrl: selected.id, indexes: [1] },
  });
  const imageToolResult = imageResult as CallToolResult;
  assert.notEqual(imageToolResult.isError, true, JSON.stringify(imageToolResult.content));
  const imageMetadata = payload<Omit<ItemImagesResult, "images"> & { images: Array<Omit<ItemImagesResult["images"][number], "data">> }>(imageToolResult);
  assert.equal(imageMetadata.count, 1);
  assert.equal(imageMetadata.images[0].index, 1);
  assert.equal("data" in imageMetadata.images[0], false);
  const imageParts = imageToolResult.content.filter((part) => part.type === "image");
  assert.equal(imageParts.length, 1);
  assert.equal(imageParts[0].type, "image");
  assert.ok(imageParts[0].data.length > 100);
  assert.match(imageParts[0].mimeType, /^image\/(jpeg|png|webp)$/);

  const invalid = await client.callTool({
    name: "xianyu_get_item",
    arguments: { idOrUrl: "not-an-item" },
  });
  assert.equal(invalid.isError, true);

  console.log(JSON.stringify({
    ok: true,
    tools: tools.tools.map((tool) => tool.name),
    firstPageIds: firstPage.items.map((item) => item.id),
    secondPageIds: secondPage.items.map((item) => item.id),
    detail: {
      id: byId.id,
      title: byId.title,
      descriptionLength: byId.description.length,
      imageCount: byId.images.length,
      seller: byId.seller.name,
    },
    sku: {
      specificationCount: skus.specifications.length,
      variantCount: skus.variants.length,
      priceText: skus.priceText,
    },
    image: {
      mimeType: imageParts[0].mimeType,
      base64Length: imageParts[0].data.length,
      byteLength: imageMetadata.images[0].byteLength,
    },
    invalidInputRejected: true,
  }, null, 2));
} finally {
  await client.close();
}

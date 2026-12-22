import { canonicalItemUrl, normalizeText } from "./search.js";

export interface SkuOption {
  id: string;
  value: string;
  selectable: boolean;
  selected: boolean;
}

export interface SkuSpecification {
  id: string;
  name: string;
  options: SkuOption[];
}

export interface SkuVariant {
  id: string;
  path: string;
  specifications: Array<{ name: string; value: string }>;
  price: number | null;
  priceText: string | null;
  quantity: number | null;
  soldOut: boolean;
  imageUrl: string | null;
}

export interface ItemSkuResult {
  id: string;
  url: string;
  hasSku: boolean;
  selectedSkuId: string | null;
  priceText: string | null;
  priceMin: number | null;
  priceMax: number | null;
  specifications: SkuSpecification[];
  variants: SkuVariant[];
  fetchedAt: string;
}

export interface RawSkuOption {
  id?: unknown;
  value?: unknown;
  canSelected?: unknown;
  selected?: unknown;
  [key: string]: unknown;
}

export interface RawSkuSpecification {
  specificationId?: unknown;
  specificationName?: unknown;
  specificationList?: RawSkuOption[] | null;
  [key: string]: unknown;
}

export interface RawSkuVariantDetail {
  skuId?: unknown;
  skuPrice?: unknown;
  quantity?: unknown;
  soldOut?: unknown;
  skuPicUrl?: unknown;
  [key: string]: unknown;
}

export interface RawSelectedSkuData {
  selectedPath?: unknown;
  skuId?: unknown;
  [key: string]: unknown;
}

export interface RawSkuItem {
  minSkuPrice?: unknown;
  maxSkuPrice?: unknown;
  [key: string]: unknown;
}

export interface RawSkuData {
  specificationInfoList?: RawSkuSpecification[] | null;
  skuInfoDetails?: Record<string, RawSkuVariantDetail> | null;
  selectedSkuData?: RawSelectedSkuData | null;
  skuItem?: RawSkuItem | null;
  [key: string]: unknown;
}

export interface RawSkuOk {
  status: "ok";
  requestedId: string;
  data: RawSkuData;
}

export interface RawSkuUnavailable {
  status: "blocked" | "missing";
  requestedId: string;
  reason: string;
}

export type RawSkuResponse = RawSkuOk | RawSkuUnavailable;

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function toText(value: unknown): string | null {
  if (typeof value === "string") {
    const trimmed = value.trim();
    return trimmed === "" ? null : trimmed;
  }
  if (typeof value === "number" && Number.isFinite(value)) {
    return String(value);
  }
  if (typeof value === "bigint") {
    return value.toString();
  }
  return null;
}

function toFiniteNumber(value: unknown): number | null {
  if (typeof value === "number") {
    return Number.isFinite(value) ? value : null;
  }
  if (typeof value === "string") {
    const text = value.trim().replace(/,/g, "").replace(/^[¥￥]\s*/, "");
    if (text === "") {
      return null;
    }
    const parsed = Number(text);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

function toBoolean(value: unknown, fallback: boolean): boolean {
  if (typeof value === "boolean") {
    return value;
  }
  if (typeof value === "number") {
    return value !== 0;
  }
  if (typeof value === "string") {
    const text = value.trim().toLowerCase();
    if (text === "true" || text === "1" || text === "yes") {
      return true;
    }
    if (text === "false" || text === "0" || text === "no" || text === "") {
      return false;
    }
  }
  return fallback;
}

function parseSpecifications(value: unknown): SkuSpecification[] {
  if (!Array.isArray(value)) {
    return [];
  }

  const specifications: SkuSpecification[] = [];
  for (const rawSpecification of value) {
    const specification = asRecord(rawSpecification);
    if (specification === null) {
      continue;
    }
    const id = toText(specification.specificationId);
    const name = normalizeText(specification.specificationName);
    if (id === null || name === "") {
      continue;
    }

    const options: SkuOption[] = [];
    const rawOptions = Array.isArray(specification.specificationList)
      ? specification.specificationList
      : [];
    for (const rawOption of rawOptions) {
      const option = asRecord(rawOption);
      if (option === null) {
        continue;
      }
      const optionId = toText(option.id);
      const optionValue = normalizeText(option.value);
      if (optionId === null || optionValue === "") {
        continue;
      }
      options.push({
        id: optionId,
        value: optionValue,
        selectable:
          option.canSelected === undefined || option.canSelected === null
            ? true
            : toBoolean(option.canSelected, true),
        selected: toBoolean(option.selected, false),
      });
    }

    specifications.push({ id, name, options });
  }

  return specifications;
}

function variantPriceText(raw: unknown, price: number | null): string | null {
  if (price === null) {
    return null;
  }
  const text = toText(raw);
  if (text === null) {
    return null;
  }
  return `¥${text.replace(/^[¥￥]\s*/, "")}`;
}

function priceToken(raw: unknown, price: number | null): string | null {
  if (price === null) {
    return null;
  }
  const text = toText(raw);
  if (text !== null) {
    const cleaned = text.replace(/^[¥￥]\s*/, "");
    if (/\d/.test(cleaned)) {
      return cleaned;
    }
  }
  return String(price);
}

function mapVariantPath(
  path: string,
  specifications: readonly SkuSpecification[],
  index: ReadonlyMap<string, { name: string; value: string }>,
): Array<{ name: string; value: string }> {
  const parts = path
    .split("#")
    .map((part) => part.trim())
    .filter((part) => part !== "");
  if (parts.length === 0) {
    throw new Error(`Cannot map SKU path "${path}": empty path`);
  }

  const mapped: Array<{ name: string; value: string }> = [];
  for (const part of parts) {
    const option = index.get(part);
    if (option === undefined) {
      throw new Error(`Cannot map SKU path "${path}": unknown option id "${part}"`);
    }
    mapped.push({ name: option.name, value: option.value });
  }

  if (mapped.length !== specifications.length) {
    throw new Error(
      `Cannot map SKU path "${path}": expected ${specifications.length} specification values, got ${mapped.length}`,
    );
  }

  return mapped;
}

export function parseSkuData(
  requestedId: string,
  data: RawSkuData,
  fetchedAt: string,
): ItemSkuResult {
  const source = asRecord(data) ?? {};
  const specifications = parseSpecifications(source.specificationInfoList);

  const optionIndex = new Map<string, { name: string; value: string }>();
  for (const specification of specifications) {
    for (const option of specification.options) {
      if (!optionIndex.has(option.id)) {
        optionIndex.set(option.id, { name: specification.name, value: option.value });
      }
    }
  }

  const variants: SkuVariant[] = [];
  const rawDetails = asRecord(source.skuInfoDetails);
  if (rawDetails !== null) {
    for (const path of Object.keys(rawDetails)) {
      const detail = asRecord(rawDetails[path]) ?? {};
      const price = toFiniteNumber(detail.skuPrice);
      const skuId = toText(detail.skuId);
      const imageUrl = toText(detail.skuPicUrl);

      variants.push({
        id: skuId ?? path,
        path,
        specifications: mapVariantPath(path, specifications, optionIndex),
        price,
        priceText: variantPriceText(detail.skuPrice, price),
        quantity: toFiniteNumber(detail.quantity),
        soldOut: toBoolean(detail.soldOut, false),
        imageUrl,
      });
    }
  }

  const selected = asRecord(source.selectedSkuData);
  const selectedSkuId = selected === null ? null : toText(selected.skuId);

  const skuItem = asRecord(source.skuItem);
  const itemMin = skuItem === null ? null : toFiniteNumber(skuItem.minSkuPrice);
  const itemMax = skuItem === null ? null : toFiniteNumber(skuItem.maxSkuPrice);
  const variantPrices = variants
    .map((variant) => variant.price)
    .filter((price): price is number => price !== null);
  const min = itemMin ?? (variantPrices.length > 0 ? Math.min(...variantPrices) : null);
  const max = itemMax ?? (variantPrices.length > 0 ? Math.max(...variantPrices) : null);

  const minToken =
    min === null
      ? null
      : (priceToken(skuItem?.minSkuPrice, itemMin) ??
        priceToken(variants.find((variant) => variant.price === min)?.priceText, min) ??
        String(min));
  const maxToken =
    max === null
      ? null
      : (priceToken(skuItem?.maxSkuPrice, itemMax) ??
        priceToken(variants.find((variant) => variant.price === max)?.priceText, max) ??
        String(max));

  let priceText: string | null = null;
  if (min !== null && max !== null && minToken !== null && maxToken !== null) {
    priceText = min === max ? `¥${minToken}` : `¥${minToken}-${maxToken}`;
  } else if (min !== null && minToken !== null) {
    priceText = `¥${minToken}`;
  } else if (max !== null && maxToken !== null) {
    priceText = `¥${maxToken}`;
  }

  return {
    id: requestedId,
    url: canonicalItemUrl(requestedId),
    hasSku: specifications.length > 0 && variants.length > 0,
    selectedSkuId,
    priceText,
    priceMin: min,
    priceMax: max,
    specifications,
    variants,
    fetchedAt,
  };
}

export function buildSkuScript(id: string): string {
  return String.raw`
const INPUT = ${JSON.stringify({ id })};
const API_MARKER = "mtop.taobao.idle.trade.order.render";
const SKU_KEYS = ["specificationInfoList", "skuInfoDetails", "selectedSkuData", "skuItem"];
const ORDER_URL = "https://www.goofish.com/create-order?itemId=" + encodeURIComponent(INPUT.id);
const TIMEOUT_MS = 30000;

const page = await getPage("p3");

function describe(error) {
  return error && error.message ? String(error.message) : String(error);
}

function findRenderResponse(events) {
  let found = null;
  if (!Array.isArray(events)) {
    return found;
  }
  for (const event of events) {
    if (!event || event.method !== "Network.responseReceived") {
      continue;
    }
    if (!event.params || !event.params.response) {
      continue;
    }
    const url = String(event.params.response.url || "");
    if (url.indexOf(API_MARKER) !== -1) {
      found = event;
    }
  }
  return found;
}

async function readPageState() {
  return await page.evaluate(() => {
    const text = document.body ? document.body.innerText || "" : "";
    return {
      order: /购买数量|订单信息/.test(text),
      blocked: /请完成.{0,8}验证|访问受限|安全验证|登录后查看|扫码登录|请先登录|请登录/.test(text),
      missing: /宝贝不存在|商品不存在|商品已失效|商品已下架|该商品已下架|已售罄|卖光了|无法购买|查询商品信息失败/.test(text),
    };
  });
}

await page.events();
await page.cdp("Network.enable");

try {
  await page.goto(ORDER_URL, { timeout: 45000 });
} catch (error) {
  const message = describe(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

let responseEvent = null;
let state = { order: false, blocked: false, missing: false };
const deadline = Date.now() + TIMEOUT_MS;

while (true) {
  const events = await page.events();
  const found = findRenderResponse(events);
  if (found) {
    responseEvent = found;
  }
  state = await readPageState();
  if (responseEvent || state.order || state.blocked || state.missing) {
    break;
  }
  if (Date.now() >= deadline) {
    break;
  }
  await page.waitForTimeout(400);
}

const trailing = findRenderResponse(await page.events());
if (trailing) {
  responseEvent = trailing;
}

if (!responseEvent) {
  if (state.blocked) {
    return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
  }
  if (state.missing) {
    return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
  }
  throw new Error("Xianyu order page did not emit " + API_MARKER + " response");
}

let bodyText;
try {
  const body = await page.cdp("Network.getResponseBody", {
    requestId: responseEvent.params.requestId,
  });
  bodyText =
    body && body.base64Encoded
      ? Buffer.from(String(body.body || ""), "base64").toString("utf8")
      : String(body && body.body ? body.body : "");
} catch (error) {
  throw new Error("Failed to read " + API_MARKER + " response body: " + describe(error));
}

let payload;
try {
  payload = JSON.parse(bodyText);
} catch {
  throw new Error("Xianyu order render response was not valid JSON");
}

const ret = Array.isArray(payload.ret) ? payload.ret.map(String) : [];
const retText = ret.join("; ");
const succeeded = ret.length === 0 || ret.some((line) => line.indexOf("SUCCESS") === 0);
if (!succeeded) {
  if (/SESSION|LOGIN|TOKEN|RGV587|VALIDATE|PUNISH|验证|登录/i.test(retText)) {
    return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
  }
  if (/QUERY_ITEM_INFO_FAILED|ITEM_NOT_FOUND|ITEM_OFF_SHELF|ITEM_SOLD|商品.{0,8}(不存在|失效|下架|售罄)/i.test(retText)) {
    return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
  }
  throw new Error("Xianyu order render failed: " + retText);
}

let root = payload.data;
if (typeof root === "string") {
  if (root.trim() === "") {
    root = null;
  } else {
    try {
      root = JSON.parse(root);
    } catch {
      throw new Error("Xianyu order render data was not valid JSON");
    }
  }
}

const components = root && Array.isArray(root.components) ? root.components : [];
let skuComponent = null;
for (const component of components) {
  const candidate = component && component.data;
  if (!candidate || typeof candidate !== "object") {
    continue;
  }
  for (const key of SKU_KEYS) {
    if (Object.prototype.hasOwnProperty.call(candidate, key)) {
      skuComponent = candidate;
      break;
    }
  }
  if (skuComponent) {
    break;
  }
}

if (skuComponent) {
  const picked = {};
  for (const key of SKU_KEYS) {
    if (Object.prototype.hasOwnProperty.call(skuComponent, key)) {
      picked[key] = skuComponent[key];
    }
  }
  return { status: "ok", requestedId: INPUT.id, data: picked };
}

if (!state.order && !state.blocked && !state.missing) {
  const remaining = deadline - Date.now();
  if (remaining > 0) {
    try {
      await page.waitForFunction(
        () => {
          const text = document.body ? document.body.innerText || "" : "";
          return /购买数量|订单信息/.test(text);
        },
        undefined,
        { timeout: Math.min(remaining, 5000) },
      );
    } catch {
      // The page may simply have no order panel to show.
    }
    state = await readPageState();
  }
}

if (state.blocked) {
  return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
}
if (state.missing) {
  return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
}
if (state.order) {
  return { status: "ok", requestedId: INPUT.id, data: {} };
}

throw new Error("Xianyu order page rendered no SKU or item content");
`;
}

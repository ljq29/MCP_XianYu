import type { ItemAttribute, ItemDetail, SellerDetail } from "./types.js";
import {
  canonicalItemUrl,
  formatPriceText,
  isItemImageUrl,
  normalizeImageUrl,
  normalizeText,
  parsePriceRange,
  uniqueStrings,
  XIANYU_ORIGIN,
} from "./search.js";

export interface RawItemPrice {
  symbol: string | null;
  number: string | null;
  origin: string | null;
  shipping: string | null;
  fans: string | null;
}

export interface RawItemSeller {
  url: string | null;
  name: string | null;
  labels: string[];
}

export interface RawItemAttribute {
  name: string;
  value: string;
}

export interface RawItemDetail {
  status: "ok";
  requestedId: string;
  url: string;
  documentTitle: string;
  price: RawItemPrice | null;
  wantText: string | null;
  viewText: string | null;
  description: string | null;
  attributes: RawItemAttribute[];
  seller: RawItemSeller | null;
  images: string[];
  services: string[];
  discounts: string[];
  directBuy: string | null;
  expandClicked: boolean;
  expandError: string | null;
}

export interface RawItemUnavailable {
  status: "missing" | "blocked";
  requestedId: string;
  url: string;
  documentTitle: string;
  reason: string;
}

export type RawItemResponse = RawItemDetail | RawItemUnavailable;

const IMAGE_VARIANT = /_(?:(\d+)x(\d+))?(?:Q(\d+))?\.(?:jpe?g|png|webp)_\.webp$/i;

export function selectItemImages(urls: readonly string[]): string[] {
  const order: string[] = [];
  const best = new Map<string, { url: string; width: number; quality: number }>();

  for (const raw of urls) {
    const normalized = normalizeImageUrl(raw);
    if (normalized === null || !isItemImageUrl(normalized)) {
      continue;
    }

    const match = IMAGE_VARIANT.exec(normalized);
    const base = match ? normalized.slice(0, match.index) : normalized;
    const width = match && match[1] ? Number(match[1]) : Number.POSITIVE_INFINITY;
    const quality = match && match[3] ? Number(match[3]) : 0;

    const current = best.get(base);
    if (current === undefined) {
      best.set(base, { url: normalized, width, quality });
      order.push(base);
      continue;
    }
    if (width > current.width || (width === current.width && quality > current.quality)) {
      best.set(base, { url: normalized, width, quality });
    }
  }

  return order.map((base) => best.get(base)?.url ?? "").filter((url) => url !== "");
}

export function normalizeDescription(value: string | null | undefined): string | null {
  if (typeof value !== "string") {
    return null;
  }
  const normalized = value
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+$/gm, "")
    .replace(/\s+$/, "")
    .replace(/\n+\s*(?:展开|收起)\s*$/, "");
  return normalized.trim() === "" ? null : normalized;
}

export function deriveItemTitle(
  description: string | null,
  documentTitle: string | null | undefined,
): string {
  if (description !== null) {
    for (const line of description.split("\n")) {
      const trimmed = line.trim();
      if (trimmed !== "" && trimmed !== "展开" && trimmed !== "收起") {
        return trimmed;
      }
    }
  }

  const stripped = normalizeText(documentTitle)
    .replace(/_闲鱼$/, "")
    .replace(/\s*-\s*闲鱼$/, "");
  if (stripped === "" || /^闲鱼(?:\s*[-_]|$)/.test(stripped)) {
    return "";
  }
  return stripped;
}

export function classifySellerLabels(labels: readonly string[]): {
  location: string | null;
  lastActive: string | null;
  accountAge: string | null;
  soldText: string | null;
  ratingText: string | null;
} {
  let location: string | null = null;
  let lastActive: string | null = null;
  let accountAge: string | null = null;
  let soldText: string | null = null;
  let ratingText: string | null = null;

  for (const raw of labels) {
    const label = normalizeText(raw);
    if (label === "") {
      continue;
    }
    if (ratingText === null && label.includes("好评")) {
      ratingText = label;
      continue;
    }
    if (soldText === null && /卖出|已售|销量/.test(label)) {
      soldText = label;
      continue;
    }
    if (accountAge === null && /来闲鱼|闲鱼龄/.test(label)) {
      accountAge = label;
      continue;
    }
    if (lastActive === null && /擦亮|来过|活跃|在线|\d+\s*(?:分钟|小时|天)前/.test(label)) {
      lastActive = label;
      continue;
    }
    if (location === null && !/卖家|信用|认证|鱼小铺|闲鱼号/.test(label)) {
      location = label;
    }
  }

  return { location, lastActive, accountAge, soldText, ratingText };
}

function normalizeProfileUrl(value: string | null): string | null {
  if (value === null || value.trim() === "") {
    return null;
  }
  try {
    const url = new URL(value, XIANYU_ORIGIN);
    if (url.protocol !== "http:" && url.protocol !== "https:") {
      return null;
    }
    url.protocol = "https:";
    url.hash = "";
    return url.href;
  } catch {
    return null;
  }
}

function buildSeller(raw: RawItemSeller | null | undefined): SellerDetail {
  if (!raw) {
    return {
      id: null,
      name: null,
      url: null,
      location: null,
      lastActive: null,
      accountAge: null,
      soldText: null,
      ratingText: null,
    };
  }

  const url = normalizeProfileUrl(raw.url);
  const id = url === null ? null : /[?&]userId=(\d+)/.exec(url)?.[1] ?? null;
  const labels = classifySellerLabels(raw.labels);
  return {
    id,
    name: normalizeText(raw.name) || null,
    url,
    ...labels,
  };
}

function normalizeAttributes(attributes: readonly RawItemAttribute[]): ItemAttribute[] {
  const result: ItemAttribute[] = [];
  const seen = new Set<string>();

  for (const attribute of attributes) {
    const name = normalizeText(attribute.name).replace(/[:：]+$/, "");
    const value = typeof attribute.value === "string" ? attribute.value.trim() : "";
    if (name === "" || value === "") {
      continue;
    }
    const key = `${name}\u0000${value}`;
    if (seen.has(key)) {
      continue;
    }
    seen.add(key);
    result.push({ name, value });
  }

  return result;
}

function buildPromotions(raw: RawItemDetail): string[] {
  return uniqueStrings(
    [
      normalizeText(raw.price?.fans),
      ...raw.discounts.map(normalizeText),
      normalizeText(raw.directBuy),
      normalizeText(raw.price?.origin),
    ].filter((value) => value !== ""),
  );
}

export function parseItemDetail(raw: RawItemDetail, fetchedAt: string): ItemDetail {
  const priceText = formatPriceText({
    sign: raw.price?.symbol,
    number: raw.price?.number,
  });
  const range = parsePriceRange(priceText);
  const description = normalizeDescription(raw.description);
  const title = deriveItemTitle(description, raw.documentTitle);
  const shippingText = normalizeText(raw.price?.shipping) || null;
  const wantText = normalizeText(raw.wantText) || null;
  const viewText = normalizeText(raw.viewText) || null;
  const seller = buildSeller(raw.seller);
  const attributes = normalizeAttributes(raw.attributes);
  const images = selectItemImages(raw.images);
  const services = uniqueStrings(raw.services.map(normalizeText).filter((value) => value !== ""));
  const promotions = buildPromotions(raw);

  const warnings: string[] = [];
  if (priceText === null) {
    warnings.push("price: not found");
  }
  if (description === null) {
    warnings.push("description: not found");
  }
  if (raw.seller === null) {
    warnings.push("seller: not found");
  } else {
    const missing: string[] = [];
    if (seller.location === null) {
      missing.push("location");
    }
    if (seller.lastActive === null) {
      missing.push("lastActive");
    }
    if (seller.accountAge === null) {
      missing.push("accountAge");
    }
    if (seller.soldText === null) {
      missing.push("soldText");
    }
    if (seller.ratingText === null) {
      missing.push("ratingText");
    }
    if (missing.length > 0) {
      warnings.push(`seller: missing ${missing.join(", ")}`);
    }
  }
  if (attributes.length === 0) {
    warnings.push("attributes: not found");
  }
  if (images.length === 0) {
    warnings.push("images: not found");
  }
  if (shippingText === null) {
    warnings.push("shipping: not found");
  }
  if (wantText === null) {
    warnings.push("wants: not found");
  }
  if (viewText === null) {
    warnings.push("views: not found");
  }
  if (raw.expandError !== null) {
    warnings.push(`description: expand click failed: ${raw.expandError}`);
  }
  if (raw.directBuy !== null || raw.price?.fans) {
    warnings.push("price: page also shows an alternate price; priceMin/priceMax use the headline price");
  }

  return {
    id: raw.requestedId,
    url: canonicalItemUrl(raw.requestedId),
    title,
    description: description ?? "",
    priceText,
    priceMin: range.min,
    priceMax: range.max,
    shippingText,
    promotions,
    services,
    wantText,
    viewText,
    seller,
    attributes,
    images,
    fetchedAt,
    warnings,
  };
}

export function buildItemScript(id: string): string {
  return String.raw`
const INPUT = ${JSON.stringify({ id })};
const page = await getPage("p2");
const MAIN_SELECTOR = '[class*="item-main-info--"]';
const itemUrl = "https://www.goofish.com/item?id=" + encodeURIComponent(INPUT.id);

try {
  await page.goto(itemUrl, { timeout: 45000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

await page.waitForFunction((selector) => {
  if (document.querySelector(selector)) {
    return true;
  }
  const body = document.body ? document.body.innerText || "" : "";
  return /宝贝被删掉|不存在|已下架|已售出/.test(body);
}, MAIN_SELECTOR, { timeout: 30000 });

const missing = await page.evaluate((selector) => !document.querySelector(selector), MAIN_SELECTOR);
if (missing) {
  const info = await page.evaluate(() => ({
    url: location.href,
    documentTitle: document.title,
    body: document.body ? (document.body.innerText || "").slice(0, 500) : "",
  }));
  if (/请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(info.body)) {
    return { status: "blocked", requestedId: INPUT.id, url: info.url, documentTitle: info.documentTitle, reason: "login or verification required" };
  }
  return { status: "missing", requestedId: INPUT.id, url: info.url, documentTitle: info.documentTitle, reason: "item deleted or unavailable" };
}

const expand = await page.evaluate((selector) => {
  const main = document.querySelector(selector);
  if (!main) {
    return { count: 0 };
  }
  let count = 0;
  for (const element of main.querySelectorAll("*")) {
    if (element.children.length === 0 && (element.textContent || "").trim() === "展开") {
      count += 1;
    }
  }
  return { count: count };
}, MAIN_SELECTOR);

let expandClicked = false;
let expandError = null;
if (expand.count > 0) {
  try {
    await page.click('text="展开"', { timeout: 3000 });
    expandClicked = true;
  } catch (error) {
    try {
      await page.click('css=[class*="item-main-info--"] :text-is("展开")', { timeout: 3000 });
      expandClicked = true;
    } catch (fallbackError) {
      expandError = fallbackError && fallbackError.message ? String(fallbackError.message) : String(fallbackError);
    }
  }
}

const raw = await page.evaluate((requestedId) => {
  const clean = (value) => (value == null ? "" : String(value)).replace(/\s+/g, " ").trim();
  const text = (element) => (element ? clean(element.innerText != null && element.innerText !== "" ? element.innerText : element.textContent) : null);
  const rawText = (element) => (element ? String(element.innerText != null && element.innerText !== "" ? element.innerText : element.textContent || "") : "");
  const classHas = (element, prefix) => {
    if (!element || !element.classList) {
      return false;
    }
    for (const name of element.classList) {
      if (name.indexOf(prefix) === 0) {
        return true;
      }
    }
    return false;
  };
  const pick = (root, prefix) => {
    if (!root) {
      return null;
    }
    const nodes = root.querySelectorAll('[class*="' + prefix + '"]');
    for (const node of nodes) {
      if (classHas(node, prefix)) {
        return node;
      }
    }
    return null;
  };
  const all = (root, prefix) => {
    const values = [];
    if (!root) {
      return values;
    }
    for (const node of root.querySelectorAll('[class*="' + prefix + '"]')) {
      if (classHas(node, prefix)) {
        values.push(node);
      }
    }
    return values;
  };

  const main = document.querySelector('[class*="item-main-info--"]');
  if (!main) {
    return null;
  }

  const valueBox = pick(main, "value--");
  const priceTips = pick(main, "tips--");
  const symbol = valueBox ? pick(valueBox, "symbol--") : null;
  const number = valueBox ? pick(valueBox, "price--") : null;
  const origin = valueBox ? pick(valueBox, "origin--") : null;
  const shipping = valueBox ? pick(valueBox, "post--") : null;
  const fans = valueBox ? pick(valueBox, "fans--") : null;

  const wantBox = priceTips ? pick(priceTips, "want--") : null;
  const wantLeaves = [];
  if (wantBox) {
    for (const element of wantBox.querySelectorAll("*")) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (value !== "") {
        wantLeaves.push(value);
      }
    }
  }
  const wantText = wantLeaves.find((value) => value.indexOf("想要") !== -1) || null;
  const viewText = wantLeaves.find((value) => value.indexOf("浏览") !== -1) || null;

  const discounts = [];
  if (priceTips) {
    for (const element of priceTips.querySelectorAll('[class*="discount"]')) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (value !== "") {
        discounts.push(value);
      }
    }
  }

  let directBuy = null;
  if (priceTips) {
    for (const element of priceTips.querySelectorAll("*")) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (/^直接买\s*[¥￥]/.test(value)) {
        directBuy = value;
        break;
      }
    }
  }

  const descriptionRoot = pick(main, "notLoginContainer--") || pick(main, "main--");
  const descEl = descriptionRoot
    ? pick(descriptionRoot, "desc--")
    : all(main, "desc--").find((element) => !element.closest('[class*="card--"]')) || null;
  const description = descEl ? rawText(descEl) : null;

  const labelsRoot = pick(main, "labels--");
  const attributes = [];
  if (labelsRoot) {
    for (const item of all(labelsRoot, "item--")) {
      const labelEl = pick(item, "label--");
      const valueEl = pick(item, "value--");
      const name = labelEl ? String(labelEl.textContent || "").replace(/\s+/g, "").replace(/[:：]+$/, "") : "";
      const value = valueEl ? String(valueEl.textContent || "").trim() : "";
      if (name !== "" && value !== "") {
        attributes.push({ name: name, value: value });
      }
    }
  }

  const sellerRoot = document.querySelector('[class*="item-user-container--"]');
  let seller = null;
  if (sellerRoot) {
    const link = sellerRoot.querySelector('a[href*="userId="]');
    seller = {
      url: link ? link.href : null,
      name: text(pick(sellerRoot, "item-user-info-nick--")),
      labels: all(sellerRoot, "item-user-info-label--").map(text).filter((value) => value !== null && value !== ""),
    };
  }

  const windowRoot = pick(document, "item-main-window--");
  const images = [];
  if (windowRoot) {
    for (const image of windowRoot.querySelectorAll("img")) {
      const source = image.getAttribute("src") || image.currentSrc || "";
      if (source !== "") {
        images.push(source);
      }
    }
  }

  const services = all(document, "promise--").map(text).filter((value) => value !== null && value !== "");

  return {
    status: "ok",
    requestedId: requestedId,
    url: location.href,
    documentTitle: document.title,
    price: {
      symbol: text(symbol),
      number: text(number),
      origin: text(origin),
      shipping: text(shipping),
      fans: text(fans),
    },
    wantText: wantText,
    viewText: viewText,
    description: description,
    attributes: attributes,
    seller: seller,
    images: images,
    services: services,
    discounts: discounts,
    directBuy: directBuy,
  };
}, INPUT.id);

if (!raw) {
  throw new Error("Xianyu item page did not render item-main-info");
}
raw.expandClicked = expandClicked;
raw.expandError = expandError;
return raw;
`;
}

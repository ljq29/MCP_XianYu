import type { SearchItem } from "./types.js";

export const XIANYU_ORIGIN = "https://www.goofish.com";
export const MAX_SEARCH_PAGE = 50;

export interface SearchBrowserInput {
  keyword: string;
  page: number;
  limit: number;
}

export interface RawSearchPrice {
  sign: string | null;
  number: string | null;
  decimal: string | null;
  text: string | null;
}

export interface RawSearchNote {
  text: string;
  title: string | null;
  strikeThrough: boolean;
}

export interface RawSearchCard {
  href: string;
  titleAttr: string | null;
  titleText: string | null;
  price: RawSearchPrice | null;
  notes: RawSearchNote[];
  sellerText: string | null;
  sellerLabels: string[];
  imageSrc: string | null;
}

export interface RawSearchPage {
  status: "ok";
  requestedPage: number;
  reachedPage: number;
  totalPages: number | null;
  noResults: boolean;
  pageOutOfRange: boolean;
  cards: RawSearchCard[];
}

export interface RawSearchBlocked {
  status: "blocked";
  reason: string;
}

export type RawSearchResponse = RawSearchPage | RawSearchBlocked;

export interface PriceRange {
  min: number | null;
  max: number | null;
}

export function normalizeText(value: unknown): string {
  return typeof value === "string" ? value.replace(/\s+/g, " ").trim() : "";
}

export function uniqueStrings(values: readonly string[]): string[] {
  const seen = new Set<string>();
  const result: string[] = [];
  for (const value of values) {
    if (value === "" || seen.has(value)) {
      continue;
    }
    seen.add(value);
    result.push(value);
  }
  return result;
}

export function buildSearchUrl(keyword: string): string {
  return `${XIANYU_ORIGIN}/search?q=${encodeURIComponent(keyword)}`;
}

export function canonicalItemUrl(id: string): string {
  return `${XIANYU_ORIGIN}/item?id=${encodeURIComponent(id)}`;
}

export function extractItemId(value: string): string | null {
  const trimmed = value.trim();
  if (trimmed === "") {
    return null;
  }
  if (/^\d{1,20}$/.test(trimmed)) {
    return trimmed;
  }

  const absolute = trimmed.startsWith("//") ? `https:${trimmed}` : trimmed;
  try {
    const url = new URL(absolute, XIANYU_ORIGIN);
    const fromQuery = url.searchParams.get("id");
    if (fromQuery !== null && /^\d{1,20}$/.test(fromQuery)) {
      return fromQuery;
    }
    const fromPath = /\/(?:item|item\.htm)\/(\d+)/.exec(url.pathname);
    if (fromPath) {
      return fromPath[1];
    }
  } catch {
    // Fall through to the loose query match below.
  }

  const loose = /(?:^|[?&])id=(\d{1,20})(?:[&#]|$)/.exec(trimmed);
  return loose ? loose[1] : null;
}

export function readQueryParam(href: string, name: string): string | null {
  const absolute = href.startsWith("//") ? `https:${href}` : href;
  try {
    const value = new URL(absolute, XIANYU_ORIGIN).searchParams.get(name);
    return value === null || value === "" ? null : value;
  } catch {
    return null;
  }
}

export function normalizeImageUrl(value: string | null | undefined): string | null {
  if (typeof value !== "string") {
    return null;
  }
  const trimmed = value.trim();
  if (trimmed === "" || trimmed.startsWith("data:")) {
    return null;
  }

  const absolute = trimmed.startsWith("//") ? `https:${trimmed}` : trimmed;
  let url: URL;
  try {
    url = new URL(absolute, XIANYU_ORIGIN);
  } catch {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return null;
  }
  if (url.hostname.endsWith("alicdn.com")) {
    url.protocol = "https:";
  }
  url.hash = "";
  url.search = "";
  return url.href;
}

export function isItemImageUrl(url: string): boolean {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return false;
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return false;
  }
  if (!/(^|\.)alicdn\.com$/.test(parsed.hostname)) {
    return false;
  }
  if (!parsed.pathname.includes("/bao/uploaded/")) {
    return false;
  }
  if (parsed.pathname.includes("/imgextra/") || parsed.pathname.includes("/tps/")) {
    return false;
  }
  if (/-2-tps-/.test(parsed.pathname)) {
    return false;
  }
  if (/!!0-(?:fleamarket|mtopupload|mytaobao)\./.test(parsed.pathname)) {
    return false;
  }
  return true;
}

export function searchImageUrl(value: string | null | undefined): string | null {
  const normalized = normalizeImageUrl(value);
  if (normalized === null || !isItemImageUrl(normalized)) {
    return null;
  }
  return normalized;
}

export function formatPriceText(
  parts: { sign?: string | null; number?: string | null; decimal?: string | null } | null | undefined,
): string | null {
  if (!parts) {
    return null;
  }
  const number = normalizeText(parts.number).replace(/^[¥￥]/, "");
  if (number === "") {
    return null;
  }
  let decimal = normalizeText(parts.decimal);
  if (decimal !== "" && !decimal.startsWith(".")) {
    decimal = `.${decimal}`;
  }
  const sign = normalizeText(parts.sign);
  const raw = `${sign}${number}${decimal}`.replace(/\s+/g, "");
  if (!/\d/.test(raw)) {
    return null;
  }
  return normalizeCurrency(raw);
}

export function normalizeCurrency(text: string): string {
  const trimmed = text.replace(/￥/g, "¥").trim();
  return /^[¥$]/.test(trimmed) ? trimmed : `¥${trimmed}`;
}

export function parsePriceRange(text: string | null | undefined): PriceRange {
  if (typeof text !== "string" || text.trim() === "") {
    return { min: null, max: null };
  }

  const normalized = text.replace(/,/g, "").replace(/￥/g, "¥");
  const numbers: number[] = [];
  const pattern = /(\d+(?:\.\d+)?)\s*(万)?/g;
  let match: RegExpExecArray | null = pattern.exec(normalized);
  while (match !== null) {
    const base = Number(match[1]);
    if (Number.isFinite(base)) {
      numbers.push(match[2] ? base * 10_000 : base);
    }
    match = pattern.exec(normalized);
  }

  if (numbers.length === 0) {
    return { min: null, max: null };
  }
  const hasRangeSeparator = /\d\s*(?:-|~|～|至|到)\s*[¥]?\s*\d/.test(normalized);
  if (numbers.length >= 2 && hasRangeSeparator) {
    return { min: numbers[0], max: numbers[1] };
  }
  return { min: numbers[0], max: numbers[0] };
}

export function parseSearchIndicator(text: string | null | undefined): {
  page: number;
  totalPages: number;
} | null {
  const normalized = normalizeText(text);
  const match = /^(\d+)\s*\/\s*(\d+)$/.exec(normalized);
  if (!match) {
    return null;
  }
  const page = Number(match[1]);
  const totalPages = Number(match[2]);
  if (!Number.isInteger(page) || !Number.isInteger(totalPages) || page < 1 || totalPages < 1) {
    return null;
  }
  return { page, totalPages };
}

export function parseSearchCards(cards: readonly RawSearchCard[]): SearchItem[] {
  const seen = new Set<string>();
  const items: SearchItem[] = [];

  for (const card of cards) {
    const id = extractItemId(card.href);
    if (id === null || seen.has(id)) {
      continue;
    }
    seen.add(id);

    const priceText =
      formatPriceText(card.price) ??
      (card.price?.text ? normalizeCurrency(card.price.text.replace(/\s+/g, "")) : null);
    const price = parsePriceRange(priceText).min;
    const notes = card.notes.filter((note) => normalizeText(note.text) !== "");
    const wantText = notes.find((note) => note.text.includes("想要"))?.text ?? null;
    const originalText =
      notes.find((note) => /^[¥￥]\s*[\d,.]+$/.test(normalizeText(note.text)) || /^原价/.test(normalizeText(note.text)))
        ?.text ?? null;
    const originalPrice = parsePriceRange(originalText).min;

    const title = normalizeText(card.titleAttr) || normalizeText(card.titleText);
    const summary = normalizeText(card.titleText) || title;

    items.push({
      id,
      url: canonicalItemUrl(id),
      categoryId: readQueryParam(card.href, "categoryId"),
      title,
      summary,
      priceText,
      price,
      originalPrice,
      wantText: wantText === null ? null : normalizeText(wantText),
      location: normalizeText(card.sellerText) || null,
      sellerLabels: uniqueStrings(card.sellerLabels.map(normalizeText).filter((label) => label !== "")),
      imageUrl: searchImageUrl(card.imageSrc),
    });
  }

  return items;
}

export function buildSearchScript(input: SearchBrowserInput): string {
  return String.raw`
const INPUT = ${JSON.stringify(input)};
const page = await getPage("p1");

const RESULT_SELECTOR = 'div[class*="search-container--"] > div[class*="feeds-list-container--"]';
const CARD_SELECTOR = 'a[href*="/item?id="]';
const INDICATOR_SELECTOR = '[class*="search-page-tiny-page--"]';
const NEXT_CONTAINER_SELECTOR = 'div[class*="search-page-tiny-container--"]';
const NEXT_ARROW_SELECTOR = 'div[class*="search-page-tiny-container--"] button:last-child [class*="search-page-tiny-arrow-right--"]';
const BLOCKED_PATTERN = /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/;

const searchUrl = "https://www.goofish.com/search?q=" + encodeURIComponent(INPUT.keyword);
try {
  await page.goto(searchUrl, { timeout: 45000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

await page.waitForFunction((args) => {
  const list = document.querySelector(args.resultSelector);
  const hasCards = !!(list && list.querySelector(args.cardSelector));
  const empty = !!document.querySelector('[class*="empty-feed-container--"]');
  const body = document.body ? document.body.innerText || "" : "";
  return hasCards || empty || /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(body);
}, { resultSelector: RESULT_SELECTOR, cardSelector: CARD_SELECTOR }, { timeout: 30000 });

async function readPage() {
  return page.evaluate((args) => {
    const resultSelector = args.resultSelector;
    const cardSelector = args.cardSelector;
    const indicatorSelector = args.indicatorSelector;

    const clean = (value) => (value == null ? "" : String(value)).replace(/\s+/g, " ").trim();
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
    const leafTexts = (root, selector) => {
      const values = [];
      if (!root) {
        return values;
      }
      for (const node of root.querySelectorAll(selector)) {
        if (node.children.length !== 0) {
          continue;
        }
        const value = clean(node.textContent);
        if (value !== "") {
          values.push({ node: node, text: value });
        }
      }
      return values;
    };

    const list = document.querySelector(resultSelector);
    const body = document.body ? document.body.innerText || "" : "";
    const indicatorEl = document.querySelector(indicatorSelector);
    const indicator = clean(indicatorEl ? indicatorEl.textContent : "");
    const indicatorMatch = /^(\d+)\s*\/\s*(\d+)$/.exec(indicator);
    const emptyContainer = document.querySelector('[class*="empty-feed-container--"]');
    const noResults = !!emptyContainer || /没有找到你想要的宝贝/.test(body);

    const cards = [];
    if (list) {
      for (const anchor of list.querySelectorAll(cardSelector)) {
        const row1 = pick(anchor, "row1-wrap-title--");
        const mainTitle = pick(anchor, "main-title--");
        const priceWrap = pick(anchor, "price-wrap--");
        const notes = [];
        for (const entry of leafTexts(anchor, '[class*="price-desc--"] *')) {
          let strikeThrough = false;
          try {
            strikeThrough = window.getComputedStyle(entry.node).textDecorationLine.indexOf("line-through") !== -1;
          } catch (error) {
            strikeThrough = false;
          }
          notes.push({
            text: entry.text,
            title: entry.node.getAttribute("title"),
            strikeThrough: strikeThrough,
          });
        }
        const sellerEl = pick(anchor, "seller-text-wrap--");
        const labels = [];
        for (const entry of leafTexts(anchor, '[class*="credit-container--"] *')) {
          labels.push(clean(entry.node.getAttribute("title")) || entry.text);
        }
        const image = pick(anchor, "feeds-image--");
        const sign = priceWrap ? pick(priceWrap, "sign--") : null;
        const number = priceWrap ? pick(priceWrap, "number--") : null;
        const decimal = priceWrap ? pick(priceWrap, "decimal--") : null;
        cards.push({
          href: anchor.getAttribute("href") || "",
          titleAttr: row1 ? row1.getAttribute("title") : null,
          titleText: clean(row1 ? row1.textContent : mainTitle ? mainTitle.textContent : ""),
          price: priceWrap
            ? {
                sign: clean(sign ? sign.textContent : ""),
                number: clean(number ? number.textContent : ""),
                decimal: clean(decimal ? decimal.textContent : ""),
                text: clean(priceWrap.textContent),
              }
            : null,
          notes: notes,
          sellerText: sellerEl ? clean(sellerEl.getAttribute("title")) || clean(sellerEl.textContent) : null,
          sellerLabels: labels,
          imageSrc: image ? image.getAttribute("src") : null,
        });
      }
    }

    const blocked =
      (!list || cards.length === 0) && /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(body)
        ? "login or verification required"
        : null;

    return {
      indicator: indicator,
      pageNumber: indicatorMatch ? Number(indicatorMatch[1]) : null,
      totalPages: indicatorMatch ? Number(indicatorMatch[2]) : null,
      noResults: noResults,
      blocked: blocked,
      cards: cards,
    };
  }, {
    resultSelector: RESULT_SELECTOR,
    cardSelector: CARD_SELECTOR,
    indicatorSelector: INDICATOR_SELECTOR,
  });
}

async function clickNext(target) {
  const availability = await page.evaluate((args) => {
    const container = document.querySelector(args.containerSelector);
    const buttons = container ? container.querySelectorAll("button") : [];
    const right = buttons.length > 0 ? buttons[buttons.length - 1] : null;
    const arrow = document.querySelector(args.arrowSelector);
    const list = document.querySelector(args.resultSelector);
    const first = list ? list.querySelector(args.cardSelector) : null;
    return {
      hasArrow: !!arrow,
      disabled: right ? !!right.disabled : true,
      prevHref: first ? first.getAttribute("href") : null,
    };
  }, {
    containerSelector: NEXT_CONTAINER_SELECTOR,
    arrowSelector: NEXT_ARROW_SELECTOR,
    resultSelector: RESULT_SELECTOR,
    cardSelector: CARD_SELECTOR,
  });

  if (!availability.hasArrow || availability.disabled) {
    return false;
  }

  await page.click(NEXT_ARROW_SELECTOR, { timeout: 10000 });

  try {
    await page.waitForFunction((args) => {
      const indicatorEl = document.querySelector(args.indicatorSelector);
      const raw = indicatorEl && indicatorEl.textContent ? indicatorEl.textContent.replace(/\s+/g, " ").trim() : "";
      const match = /^(\d+)\s*\/\s*(\d+)$/.exec(raw);
      const list = document.querySelector(args.resultSelector);
      const count = list ? list.querySelectorAll(args.cardSelector).length : 0;
      const first = list ? list.querySelector(args.cardSelector) : null;
      const firstHref = first ? first.getAttribute("href") : null;
      return !!match && Number(match[1]) === args.target && count > 0 && !!firstHref && firstHref !== args.prevHref;
    }, {
      target: target,
      prevHref: availability.prevHref,
      resultSelector: RESULT_SELECTOR,
      cardSelector: CARD_SELECTOR,
      indicatorSelector: INDICATOR_SELECTOR,
    }, { timeout: 20000 });
    return true;
  } catch (error) {
    const after = await readPage();
    if (after.pageNumber === null || after.pageNumber !== target) {
      return false;
    }
    if (after.cards.length > 0) {
      return true;
    }
    throw error;
  }
}

async function loadLazyImages() {
  const bounds = await page.evaluate((args) => {
    const list = document.querySelector(args.resultSelector);
    if (!list) {
      return { bottom: 0, viewport: window.innerHeight };
    }
    const rect = list.getBoundingClientRect();
    return { bottom: rect.bottom + window.scrollY, viewport: window.innerHeight };
  }, { resultSelector: RESULT_SELECTOR });

  if (bounds.bottom <= 0) {
    return;
  }

  const step = Math.max(300, Math.floor(bounds.viewport * 0.75));
  for (let y = 0; y <= bounds.bottom; y += step) {
    await page.evaluate((top) => window.scrollTo(0, top), y);
    try {
      await page.waitForFunction((args) => {
        const list = document.querySelector(args.resultSelector);
        if (!list) {
          return true;
        }
        for (const image of list.querySelectorAll('img[class*="feeds-image--"]')) {
          const rect = image.getBoundingClientRect();
          if (rect.bottom <= 0 || rect.top >= window.innerHeight) {
            continue;
          }
          const src = image.getAttribute("src") || "";
          if (src.indexOf("bao/uploaded") === -1) {
            return false;
          }
        }
        return true;
      }, { resultSelector: RESULT_SELECTOR }, { timeout: 1500 });
    } catch (error) {
      const message = error && error.message ? String(error.message) : String(error);
      if (!/timed?\s*out|timeout/i.test(message)) {
        throw error;
      }
    }
  }

  await page.evaluate(() => window.scrollTo(0, 0));
}

let state = await readPage();
if (state.blocked) {
  return { status: "blocked", reason: state.blocked };
}
if (state.noResults) {
  const pageNumber = state.pageNumber === null ? 1 : state.pageNumber;
  return {
    status: "ok",
    requestedPage: INPUT.page,
    reachedPage: pageNumber,
    totalPages: state.totalPages,
    noResults: true,
    pageOutOfRange: false,
    cards: [],
  };
}

let currentPage = state.pageNumber === null ? 1 : state.pageNumber;
let totalPages = state.totalPages;

if (INPUT.page > 1) {
  if (totalPages !== null && INPUT.page > totalPages) {
    return {
      status: "ok",
      requestedPage: INPUT.page,
      reachedPage: currentPage,
      totalPages: totalPages,
      noResults: false,
      pageOutOfRange: true,
      cards: [],
    };
  }
  while (currentPage < INPUT.page) {
    const advanced = await clickNext(currentPage + 1);
    if (!advanced) {
      return {
        status: "ok",
        requestedPage: INPUT.page,
        reachedPage: currentPage,
        totalPages: totalPages,
        noResults: false,
        pageOutOfRange: true,
        cards: [],
      };
    }
    currentPage += 1;
  }
}

await loadLazyImages();
state = await readPage();
if (state.blocked) {
  return { status: "blocked", reason: state.blocked };
}
const cards = state.cards.slice();
totalPages = state.totalPages === null ? totalPages : state.totalPages;

return {
  status: "ok",
  requestedPage: INPUT.page,
  reachedPage: currentPage,
  totalPages: totalPages,
  noResults: false,
  pageOutOfRange: false,
  cards: cards.slice(0, INPUT.limit),
};
`;
}

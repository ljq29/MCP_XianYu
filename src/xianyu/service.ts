import type { BrowserSession } from "../ego/browser.js";
import {
  buildChatReadScript,
  buildChatSendScript,
  parseChatData,
  parseSentMessage,
  type ItemChatResult,
  type RawChatData,
  type RawChatResponse,
  type SendChatMessageResult,
} from "./chat.js";
import { isXianyuError, XIANYU_ERROR_CODES, XianyuError } from "./errors.js";
import { downloadImages } from "./image-content.js";
import { buildItemScript, parseItemDetail, type RawItemDetail, type RawItemResponse } from "./item.js";
import {
  buildSearchScript,
  extractItemId,
  MAX_SEARCH_PAGE,
  parseSearchCards,
  type RawSearchCard,
  type RawSearchResponse,
} from "./search.js";
import { buildSkuScript, parseSkuData, type ItemSkuResult, type RawSkuResponse } from "./sku.js";
import type {
  ChatInput,
  ItemDetail,
  ItemImagesInput,
  ItemImagesResult,
  ItemInput,
  SearchInput,
  SearchResult,
  SendChatMessageInput,
  XianyuToolService,
} from "./types.js";

const DEFAULT_SEARCH_LIMIT = 20;
const MAX_SEARCH_LIMIT = 30;
const MAX_KEYWORD_LENGTH = 100;
const SEARCH_TIMEOUT_MS = 45_000;
const SEARCH_PAGE_STEP_TIMEOUT_MS = 8_000;
const MAX_SEARCH_TIMEOUT_MS = 300_000;
const ITEM_TIMEOUT_MS = 60_000;
const DEFAULT_IMAGE_COUNT = 3;
const MAX_IMAGE_COUNT = 4;
const CHAT_DEFAULT_LIMIT = 20;
const CHAT_MAX_LIMIT = 50;
const CHAT_MAX_MESSAGE_LENGTH = 2_000;
const CHAT_TIMEOUT_MS = 90_000;

export class XianyuService implements XianyuToolService {
  private readonly browser: BrowserSession;
  private readonly imageDownloader: typeof downloadImages;

  constructor(browser: BrowserSession, imageDownloader: typeof downloadImages = downloadImages) {
    this.browser = browser;
    this.imageDownloader = imageDownloader;
  }

  async checkHealth(): Promise<void> {
    await this.browser.checkHealth();
  }

  async search(input: SearchInput): Promise<SearchResult> {
    const keyword = typeof input.keyword === "string" ? input.keyword.trim() : "";
    if (keyword === "") {
      throw new XianyuError(XIANYU_ERROR_CODES.invalidKeyword, "keyword must be a non-empty string");
    }
    if (keyword.length > MAX_KEYWORD_LENGTH) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidKeyword,
        `keyword must be ${MAX_KEYWORD_LENGTH} characters or fewer`,
      );
    }

    const page = input.page ?? 1;
    if (!Number.isInteger(page) || page < 1 || page > MAX_SEARCH_PAGE) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidPage,
        `page must be an integer between 1 and ${MAX_SEARCH_PAGE}`,
      );
    }

    const limit = input.limit ?? DEFAULT_SEARCH_LIMIT;
    if (!Number.isInteger(limit) || limit < 1 || limit > MAX_SEARCH_LIMIT) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidLimit,
        `limit must be an integer between 1 and ${MAX_SEARCH_LIMIT}`,
      );
    }

    const raw = await this.execute(
      buildSearchScript({ keyword, page, limit }),
      searchTimeout(page),
      "search",
      "p1",
    );

    if (!isRecord(raw) || (raw.status !== "ok" && raw.status !== "blocked")) {
      throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu search returned an unexpected payload");
    }
    const response = raw as unknown as RawSearchResponse;

    if (response.status === "blocked") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.blocked,
        `Xianyu blocked the search request: ${response.reason}`,
        { details: { keyword, page } },
      );
    }

    const totalPages =
      typeof response.totalPages === "number" && Number.isInteger(response.totalPages)
        ? response.totalPages
        : null;

    if (response.pageOutOfRange) {
      const suffix = totalPages === null ? "" : ` (last page is ${totalPages})`;
      throw new XianyuError(
        XIANYU_ERROR_CODES.pageOutOfRange,
        `Search page ${page} is beyond the last available page${suffix}`,
        { details: { page, totalPages } },
      );
    }

    const cards = Array.isArray(response.cards) ? (response.cards as RawSearchCard[]) : [];
    const items = parseSearchItemsSafe(cards, limit);
    if (cards.length > 0 && items.length === 0) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.parseError,
        "Xianyu search returned cards but none could be parsed",
        { details: { keyword, page } },
      );
    }

    return {
      keyword,
      page,
      pageSize: limit,
      totalPages,
      count: items.length,
      items,
    };
  }

  async getItem(input: ItemInput): Promise<ItemDetail> {
    const id = resolveItemId(input.idOrUrl);

    const raw = await this.execute(buildItemScript(id), ITEM_TIMEOUT_MS, "item", "p2");
    if (!isRecord(raw) || (raw.status !== "ok" && raw.status !== "missing" && raw.status !== "blocked")) {
      throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu item page returned an unexpected payload");
    }
    const response = raw as unknown as RawItemResponse;

    if (response.status === "blocked") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.blocked,
        `Xianyu blocked the item request: ${response.reason}`,
        { details: { id } },
      );
    }
    if (response.status === "missing") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.notFound,
        `Xianyu item ${id} was not found: ${response.reason}`,
        { details: { id } },
      );
    }

    if (response.status === "ok") {
      return parseItemDetailSafe(response);
    }

    throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu item page returned an unexpected payload");
  }

  async getSkus(input: ItemInput): Promise<ItemSkuResult> {
    const id = resolveItemId(input.idOrUrl);

    const raw = await this.execute(buildSkuScript(id), ITEM_TIMEOUT_MS, "SKU", "p3");
    if (!isRecord(raw) || (raw.status !== "ok" && raw.status !== "missing" && raw.status !== "blocked")) {
      throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu SKU request returned an unexpected payload");
    }
    const response = raw as unknown as RawSkuResponse;
    if (response.status === "blocked") {
      throw new XianyuError(XIANYU_ERROR_CODES.blocked, `Xianyu blocked the SKU request: ${response.reason}`);
    }
    if (response.status === "missing") {
      throw new XianyuError(XIANYU_ERROR_CODES.notFound, `Xianyu item ${id} was not found: ${response.reason}`);
    }
    if (response.status === "ok") {
      try {
        return parseSkuData(id, response.data, new Date().toISOString());
      } catch (error) {
        throw new XianyuError(
          XIANYU_ERROR_CODES.parseError,
          `Failed to parse Xianyu SKU data: ${messageOf(error)}`,
          { cause: error },
        );
      }
    }

    throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu SKU request returned an unexpected payload");
  }

  async getItemImages(input: ItemImagesInput): Promise<ItemImagesResult> {
    if (
      input.indexes !== undefined &&
      (input.indexes.length < 1 ||
        input.indexes.length > MAX_IMAGE_COUNT ||
        input.indexes.some((index) => !Number.isInteger(index) || index < 1))
    ) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidImageIndex,
        `indexes must contain 1-${MAX_IMAGE_COUNT} positive integers`,
      );
    }

    const detail = await this.getItem(input);
    if (detail.images.length === 0) {
      throw new XianyuError(XIANYU_ERROR_CODES.imagesNotFound, `Xianyu item ${detail.id} has no images`);
    }

    const indexes = input.indexes === undefined
      ? detail.images.slice(0, DEFAULT_IMAGE_COUNT).map((_, index) => index + 1)
      : [...new Set(input.indexes)];
    if (indexes.some((index) => index > detail.images.length)) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidImageIndex,
        `image index exceeds the item's ${detail.images.length} available images`,
      );
    }

    const urls = indexes.map((index) => detail.images[index - 1] as string);
    let downloaded: Awaited<ReturnType<typeof downloadImages>>;
    try {
      downloaded = await this.imageDownloader(urls);
    } catch (error) {
      throw new XianyuError(XIANYU_ERROR_CODES.imageDownload, `Failed to download item images: ${messageOf(error)}`, {
        cause: error,
      });
    }
    if (downloaded.length !== indexes.length) {
      throw new XianyuError(XIANYU_ERROR_CODES.imageDownload, "Image downloader returned an unexpected result count");
    }

    return {
      id: detail.id,
      totalImages: detail.images.length,
      count: downloaded.length,
      images: downloaded.map((image, position) => ({ ...image, index: indexes[position] as number })),
    };
  }

  async getChat(
    input: ChatInput,
    options: { pageLabel?: string; conversationId?: string | null } = {},
  ): Promise<ItemChatResult> {
    const id = resolveItemId(input.idOrUrl);
    const limit = input.limit ?? CHAT_DEFAULT_LIMIT;
    if (!Number.isInteger(limit) || limit < 1 || limit > CHAT_MAX_LIMIT) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidLimit,
        `limit must be an integer between 1 and ${CHAT_MAX_LIMIT}`,
      );
    }

    const pageLabel = options.pageLabel ?? "p2";
    const data = await this.executeChat(
      buildChatReadScript(id, limit, { pageLabel, conversationId: options.conversationId ?? undefined }),
      id,
      "chat read",
      pageLabel,
    );
    try {
      return parseChatData(id, data, new Date().toISOString());
    } catch (error) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.parseError,
        `Failed to parse Xianyu chat: ${messageOf(error)}`,
        { cause: error },
      );
    }
  }

  async sendChatMessage(input: SendChatMessageInput): Promise<SendChatMessageResult> {
    if (input.confirm !== true) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.confirmationRequired,
        "Sending a chat message requires confirm=true after explicit user approval",
      );
    }
    if (
      typeof input.text !== "string" ||
      input.text.trim() === "" ||
      input.text.length > CHAT_MAX_MESSAGE_LENGTH
    ) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidMessage,
        `text must be a non-empty string of at most ${CHAT_MAX_MESSAGE_LENGTH} characters`,
      );
    }

    const id = resolveItemId(input.idOrUrl);
    const data = await this.executeChat(buildChatSendScript(id, input.text), id, "chat send");
    try {
      return parseSentMessage(id, data, input.text, new Date().toISOString());
    } catch (error) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.parseError,
        `Failed to verify the sent Xianyu message: ${messageOf(error)}`,
        { cause: error },
      );
    }
  }

  private async executeChat(script: string, id: string, action: string, lane = "p2"): Promise<RawChatData> {
    const raw = await this.execute(script, CHAT_TIMEOUT_MS, action, lane);
    if (
      !isRecord(raw) ||
      (raw.status !== "ok" && raw.status !== "missing" && raw.status !== "blocked" && raw.status !== "unconfirmed")
    ) {
      throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu chat returned an unexpected payload");
    }
    const response = raw as unknown as RawChatResponse;
    if (response.status === "blocked") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.blocked,
        `Xianyu blocked the ${action} request: ${response.reason}`,
        { details: { id } },
      );
    }
    if (response.status === "missing") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.notFound,
        `Xianyu ${action} target was not found: ${response.reason}`,
        { details: { id } },
      );
    }
    if (response.status === "unconfirmed") {
      throw new XianyuError(
        XIANYU_ERROR_CODES.sendUnconfirmed,
        `Xianyu ${action} was not confirmed: ${response.reason}`,
        { details: { id, ...(response.detail ?? {}) } },
      );
    }
    if (response.status === "ok") {
      return response.data;
    }

    throw new XianyuError(XIANYU_ERROR_CODES.parseError, "Xianyu chat returned an unexpected payload");
  }

  private async execute(script: string, timeoutMs: number, action: string, lane: string): Promise<unknown> {
    try {
      return await this.browser.execute<unknown>(script, timeoutMs, lane);
    } catch (error) {
      if (isXianyuError(error)) {
        throw error;
      }
      const message = messageOf(error);
      const code = /timed?\s*out|timeout/i.test(message)
        ? XIANYU_ERROR_CODES.timeout
        : XIANYU_ERROR_CODES.browserError;
      throw new XianyuError(code, `Xianyu ${action} failed: ${message}`, { cause: error });
    }
  }
}

function parseSearchItemsSafe(cards: RawSearchCard[], limit: number) {
  try {
    return parseSearchCards(cards).slice(0, limit);
  } catch (error) {
    throw new XianyuError(
      XIANYU_ERROR_CODES.parseError,
      `Failed to parse Xianyu search results: ${messageOf(error)}`,
      { cause: error },
    );
  }
}

function parseItemDetailSafe(raw: RawItemDetail): ItemDetail {
  try {
    return parseItemDetail(raw, new Date().toISOString());
  } catch (error) {
    throw new XianyuError(
      XIANYU_ERROR_CODES.parseError,
      `Failed to parse Xianyu item detail: ${messageOf(error)}`,
      { cause: error },
    );
  }
}

function resolveItemId(value: unknown): string {
  const idOrUrl = typeof value === "string" ? value.trim() : "";
  if (idOrUrl === "") {
    throw new XianyuError(XIANYU_ERROR_CODES.invalidItemId, "idOrUrl must be a Xianyu item id or url");
  }
  const id = extractItemId(idOrUrl);
  if (id === null) {
    throw new XianyuError(
      XIANYU_ERROR_CODES.invalidItemId,
      `idOrUrl is not a Xianyu item id or url: ${idOrUrl}`,
    );
  }
  return id;
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function searchTimeout(page: number): number {
  const navigationSteps = Math.max(0, page - 1);
  return Math.min(MAX_SEARCH_TIMEOUT_MS, SEARCH_TIMEOUT_MS + navigationSteps * SEARCH_PAGE_STEP_TIMEOUT_MS);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

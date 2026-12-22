export const XIANYU_ERROR_CODES = {
  invalidKeyword: "invalid_keyword",
  invalidPage: "invalid_page",
  invalidLimit: "invalid_limit",
  invalidItemId: "invalid_item_id",
  invalidImageIndex: "invalid_image_index",
  imagesNotFound: "images_not_found",
  imageDownload: "image_download_error",
  invalidMessage: "invalid_message",
  confirmationRequired: "confirmation_required",
  sendUnconfirmed: "send_unconfirmed",
  invalidAck: "invalid_ack",
  watchLimitReached: "watch_limit_reached",
  blocked: "blocked",
  notFound: "not_found",
  pageOutOfRange: "page_out_of_range",
  timeout: "timeout",
  browserError: "browser_error",
  parseError: "parse_error",
} as const;

export type XianyuErrorCode = (typeof XIANYU_ERROR_CODES)[keyof typeof XIANYU_ERROR_CODES];

export interface XianyuErrorOptions {
  cause?: unknown;
  details?: Record<string, unknown>;
}

export class XianyuError extends Error {
  readonly code: XianyuErrorCode;
  readonly details?: Record<string, unknown>;

  constructor(code: XianyuErrorCode, message: string, options: XianyuErrorOptions = {}) {
    super(message, options.cause === undefined ? undefined : { cause: options.cause });
    this.name = "XianyuError";
    this.code = code;
    this.details = options.details;
  }
}

export function isXianyuError(value: unknown): value is XianyuError {
  return value instanceof XianyuError;
}

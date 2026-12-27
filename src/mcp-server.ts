import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { z } from "zod";
import { isXianyuError } from "./xianyu/errors.js";
import type { InboxController } from "./xianyu/inbox.js";
import { MAX_SEARCH_PAGE } from "./xianyu/search.js";
import type { XianyuToolService } from "./xianyu/types.js";

export const SERVER_NAME = "xianyu";
export const SERVER_VERSION = "0.1.0";

export const SELLER_COMMUNICATION_RULES =
  "Xianyu seller communication rules (MUST follow for every seller message): " +
  "1) Never disclose or fabricate the buyer's purpose, identity, or background " +
  "(for example 自用, 工作, 开发, 跑 AI, 送人, 学生) — never use it as a bargaining reason. " +
  "2) Keep messages limited to price and product facts: model, configuration, condition, warranty, accessories, " +
  "and trade method. Ask directly how much the seller can accept or what the lowest price is. " +
  "3) Never ask the seller whether 验货宝 is supported and never add it to the question list; " +
  "decide inspection-service eligibility from the listing and platform rules yourself.";

export interface ToolErrorPayload {
  code: string;
  message: string;
  details?: Record<string, unknown>;
}

const SECRET_PATTERNS: Array<[RegExp, string]> = [
  [/(Bearer\s+)[A-Za-z0-9._~+/=-]{6,}/gi, "$1***"],
  [/\b(xy|egb)_[A-Za-z0-9_-]{6,}\b/g, "$1_***"],
  [
    /\b(token|authorization|api[_-]?key|secret)(["']?\s*[:=]\s*["']?)[^\s"',;}]{4,}/gi,
    "$1$2***",
  ],
];

export function redactSecrets(text: string): string {
  return SECRET_PATTERNS.reduce((current, [pattern, replacement]) => current.replace(pattern, replacement), text);
}

function errorCode(error: unknown): string {
  if (error && typeof error === "object") {
    const candidate = (error as { code?: unknown }).code;
    if (typeof candidate === "string" && candidate.trim() !== "") {
      return candidate;
    }
    const name = (error as { name?: unknown }).name;
    if (typeof name === "string" && name === "ZodError") {
      return "invalid_input";
    }
  }
  return "xianyu_error";
}

function errorMessage(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  const trimmed = message.trim();
  return trimmed === "" ? "Unknown error" : redactSecrets(trimmed);
}

const messageStatusSchema = z.enum(["unread", "delivered", "read"]);
const chatMessageSchema = z.object({
  sender: z.enum(["me", "seller", "unknown"]),
  text: z.string(),
  time: z.string().nullable(),
  status: messageStatusSchema.optional(),
  messageId: z.string().optional(),
});

const searchItemSchema = z.object({
  id: z.string(),
  url: z.string(),
  categoryId: z.string().nullable(),
  title: z.string(),
  summary: z.string(),
  priceText: z.string().nullable(),
  price: z.number().nullable(),
  originalPrice: z.number().nullable(),
  wantText: z.string().nullable(),
  location: z.string().nullable(),
  sellerLabels: z.array(z.string()),
  imageUrl: z.string().nullable(),
});

const searchOutputSchema = z.object({
  keyword: z.string(),
  page: z.number().int(),
  pageSize: z.number().int(),
  totalPages: z.number().int().nullable(),
  count: z.number().int(),
  items: z.array(searchItemSchema),
});

const itemOutputSchema = z.object({
  id: z.string(),
  url: z.string(),
  title: z.string(),
  description: z.string(),
  priceText: z.string().nullable(),
  priceMin: z.number().nullable(),
  priceMax: z.number().nullable(),
  shippingText: z.string().nullable(),
  promotions: z.array(z.string()),
  services: z.array(z.string()),
  wantText: z.string().nullable(),
  viewText: z.string().nullable(),
  seller: z.object({
    id: z.string().nullable(),
    name: z.string().nullable(),
    url: z.string().nullable(),
    location: z.string().nullable(),
    lastActive: z.string().nullable(),
    accountAge: z.string().nullable(),
    soldText: z.string().nullable(),
    ratingText: z.string().nullable(),
  }),
  attributes: z.array(z.object({ name: z.string(), value: z.string() })),
  images: z.array(z.string()),
  fetchedAt: z.string(),
  warnings: z.array(z.string()),
});

const skuOutputSchema = z.object({
  id: z.string(),
  url: z.string(),
  hasSku: z.boolean(),
  selectedSkuId: z.string().nullable(),
  priceText: z.string().nullable(),
  priceMin: z.number().nullable(),
  priceMax: z.number().nullable(),
  specifications: z.array(
    z.object({
      id: z.string(),
      name: z.string(),
      options: z.array(
        z.object({
          id: z.string(),
          value: z.string(),
          selectable: z.boolean(),
          selected: z.boolean(),
        }),
      ),
    }),
  ),
  variants: z.array(
    z.object({
      id: z.string(),
      path: z.string(),
      specifications: z.array(z.object({ name: z.string(), value: z.string() })),
      price: z.number().nullable(),
      priceText: z.string().nullable(),
      quantity: z.number().nullable(),
      soldOut: z.boolean(),
      imageUrl: z.string().nullable(),
    }),
  ),
  fetchedAt: z.string(),
});

const itemImagesOutputSchema = z.object({
  id: z.string(),
  totalImages: z.number().int(),
  count: z.number().int(),
  images: z.array(
    z.object({
      index: z.number().int(),
      url: z.string(),
      mimeType: z.string(),
      byteLength: z.number().int(),
    }),
  ),
});

const chatOutputSchema = z.object({
  itemId: z.string(),
  sellerId: z.string().nullable(),
  sellerName: z.string().nullable(),
  conversationId: z.string().nullable(),
  url: z.string(),
  messages: z.array(chatMessageSchema),
  fetchedAt: z.string(),
});

const sendMessageOutputSchema = z.object({
  itemId: z.string(),
  sellerId: z.string().nullable(),
  sellerName: z.string().nullable(),
  conversationId: z.string().nullable(),
  sent: z.literal(true),
  message: z.string(),
  sentAt: z.string(),
  receipt: z.object({
    basis: z.enum(["dom", "dom+server"]),
    inputCleared: z.boolean(),
    messageAppeared: z.boolean(),
    deliveryStatus: z.enum(["unread", "delivered", "read", "sent"]).nullable(),
    messageId: z.string().nullable(),
    serverAck: z
      .object({
        method: z.string(),
        url: z.string(),
        httpStatus: z.number().int().nullable(),
        ok: z.boolean().nullable(),
        messageId: z.string().nullable(),
        responseSnippet: z.string().nullable(),
      })
      .nullable(),
  }),
});

const conversationViewSchema = z.object({
  itemId: z.string(),
  sellerId: z.string().nullable(),
  sellerName: z.string().nullable(),
  conversationId: z.string().nullable(),
  watchedAt: z.string(),
  seeded: z.boolean(),
  lastPolledAt: z.string().nullable(),
  lastError: z.string().nullable(),
  pendingCount: z.number().int(),
});

const watchChatOutputSchema = z.object({
  active: z.boolean(),
  itemId: z.string().optional(),
  removed: z.boolean().optional(),
  conversation: conversationViewSchema.optional(),
});

const inboxMessageSchema = z.object({
  id: z.string(),
  itemId: z.string(),
  sellerId: z.string().nullable(),
  sellerName: z.string().nullable(),
  conversationId: z.string().nullable(),
  sender: z.enum(["me", "seller", "unknown"]),
  text: z.string(),
  time: z.string().nullable(),
  status: z.string().nullable(),
  messageId: z.string().nullable(),
  receivedAt: z.string(),
  ackedAt: z.string().nullable(),
});

const waitForMessagesOutputSchema = z.object({
  status: z.enum(["messages", "timeout"]),
  messages: z.array(inboxMessageSchema),
  pendingCount: z.number().int(),
});

const readInboxOutputSchema = z.object({
  messages: z.array(inboxMessageSchema),
  pendingCount: z.number().int(),
});

const ackMessagesOutputSchema = z.object({
  acked: z.number().int(),
  ackedIds: z.array(z.string()),
  pendingCount: z.number().int(),
});

const watchStatusOutputSchema = z.object({
  watcher: z.object({
    running: z.boolean(),
    polling: z.boolean(),
    intervalMs: z.number().int(),
    maxWatched: z.number().int(),
  }),
  conversations: z.array(conversationViewSchema),
  pendingCount: z.number().int(),
});

function successResult(value: object) {
  return {
    content: [{ type: "text" as const, text: JSON.stringify(value, null, 2) }],
    structuredContent: value as unknown as Record<string, unknown>,
  };
}

function failureResult(error: unknown) {
  const payload: ToolErrorPayload = {
    code: errorCode(error),
    message: errorMessage(error),
  };
  if (isXianyuError(error) && error.details !== undefined) {
    payload.details = error.details;
  }

  return {
    isError: true,
    content: [{ type: "text" as const, text: JSON.stringify(payload) }],
  };
}

export function createMcpServer(service: XianyuToolService, inbox: InboxController): McpServer {
  const server = new McpServer(
    { name: SERVER_NAME, version: SERVER_VERSION },
    { instructions: SELLER_COMMUNICATION_RULES },
  );

  server.registerTool(
    "xianyu_search",
    {
      title: "Search Xianyu listings",
      description:
        "Search second-hand listings on Xianyu (闲鱼) by keyword. Returns a page of matching items with " +
        "id, url, title, price text, location and seller labels. Use xianyu_get_item with an item id or " +
        "url to read the full detail page.",
      inputSchema: {
        keyword: z.string().trim().min(1).describe("Search keyword, for example 机械键盘 or iPhone 15"),
        page: z.number().int().min(1).max(MAX_SEARCH_PAGE).default(1).describe("1-based result page, 1-50, defaults to 1"),
        limit: z.number().int().min(1).max(30).default(20).describe("Items per page, 1-30, defaults to 20"),
      },
      outputSchema: searchOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: true },
    },
    async ({ keyword, page, limit }) => {
      try {
        const result = await service.search({ keyword, page, limit });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_get_item",
    {
      title: "Get a Xianyu listing",
      description:
        "Fetch the complete detail page of one Xianyu listing by item id or url: description, price range, " +
        "shipping, services, seller profile, attributes and image urls.",
      inputSchema: {
        idOrUrl: z
          .string()
          .trim()
          .min(1)
          .describe("Xianyu item id (for example 812345678901) or a full item url"),
      },
      outputSchema: itemOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: true },
    },
    async ({ idOrUrl }) => {
      try {
        const result = await service.getItem({ idOrUrl });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_get_item_skus",
    {
      title: "Get Xianyu listing SKUs",
      description:
        "Read a Xianyu listing's SKU specifications and variants, including option names, per-variant price, " +
        "stock quantity, sold-out state, selected SKU and variant image urls. Returns hasSku=false for items without variants.",
      inputSchema: {
        idOrUrl: z.string().trim().min(1).describe("Xianyu item id or a full item url"),
      },
      outputSchema: skuOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: true },
    },
    async ({ idOrUrl }) => {
      try {
        const result = await service.getSkus({ idOrUrl });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_get_item_images",
    {
      title: "View Xianyu listing images",
      description:
        "Download a Xianyu listing's images and return them as MCP image content for visual inspection. " +
        "By default the first 3 images are returned; select up to 4 images with 1-based indexes.",
      inputSchema: {
        idOrUrl: z.string().trim().min(1).describe("Xianyu item id or a full item url"),
        indexes: z
          .array(z.number().int().min(1))
          .min(1)
          .max(4)
          .optional()
          .describe("Optional 1-based image indexes, up to 4; defaults to the first 3"),
      },
      outputSchema: itemImagesOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: true },
    },
    async ({ idOrUrl, indexes }) => {
      try {
        const result = await service.getItemImages({ idOrUrl, indexes });
        const metadata = {
          id: result.id,
          totalImages: result.totalImages,
          count: result.count,
          images: result.images.map(({ data: _data, ...image }) => image),
        };
        return {
          content: [
            { type: "text" as const, text: JSON.stringify(metadata, null, 2) },
            ...result.images.map((image) => ({
              type: "image" as const,
              data: image.data,
              mimeType: image.mimeType,
            })),
          ],
          structuredContent: metadata,
        };
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_get_chat",
    {
      title: "Read a Xianyu seller chat",
      description:
        "Open the chat for a Xianyu listing's seller and read recent text messages. Opening the conversation may mark it as read.",
      inputSchema: {
        idOrUrl: z.string().trim().min(1).describe("Xianyu item id or a full item url"),
        limit: z
          .number()
          .int()
          .min(1)
          .max(50)
          .default(20)
          .describe("Number of recent messages to return, 1-50, defaults to 20"),
      },
      outputSchema: chatOutputSchema,
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
    },
    async ({ idOrUrl, limit }) => {
      try {
        const result = await service.getChat({ idOrUrl, limit });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_send_chat_message",
    {
      title: "Send a Xianyu seller message",
      description:
        "Send one text message to the seller of a Xianyu listing. Call only after the user has approved the exact " +
        "seller and message text; confirm must be true. Success is reported only after the chat UI shows the sent message. " +
        "Follow the seller communication rules: never disclose or fabricate the buyer's purpose, identity, or background " +
        "(自用/工作/开发/跑AI/送人/学生 etc.); negotiate only on price and product facts (model, configuration, condition, " +
        "warranty, accessories, trade method); never ask whether 验货宝 is supported—judge that from the listing separately.",
      inputSchema: {
        idOrUrl: z.string().trim().min(1).describe("Xianyu item id or a full item url"),
        text: z
          .string()
          .min(1)
          .max(2000)
          .describe("Exact message text to send, at most 2000 characters"),
        confirm: z
          .literal(true)
          .describe("Must be true only after explicit user approval of the exact seller and message"),
      },
      outputSchema: sendMessageOutputSchema,
      annotations: {
        readOnlyHint: false,
        destructiveHint: true,
        idempotentHint: false,
        openWorldHint: true,
      },
    },
    async ({ idOrUrl, text, confirm }) => {
      try {
        const result = await service.sendChatMessage({ idOrUrl, text, confirm });
        try {
          await inbox.ensureWatched(result.itemId, text);
        } catch (error) {
          console.error(`[xianyu-mcp] failed to watch conversation after send: ${errorMessage(error)}`);
        }
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_watch_chat",
    {
      title: "Watch a Xianyu conversation for replies",
      description:
        "Start or stop watching a Xianyu listing's seller conversation. While watched, the background watcher " +
        "polls the chat on its interval and appends new seller messages to the local inbox (read them with " +
        "xianyu_wait_for_messages or xianyu_read_inbox). Watching establishes a baseline and does not replay old " +
        "messages. Polling opens the chat page, which may mark messages as read. Sending a message with " +
        "xianyu_send_chat_message also starts watching that conversation.",
      inputSchema: {
        idOrUrl: z.string().trim().min(1).describe("Xianyu item id or a full item url"),
        active: z.boolean().default(true).describe("true to watch the conversation, false to stop watching"),
      },
      outputSchema: watchChatOutputSchema,
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
    },
    async ({ idOrUrl, active }) => {
      try {
        if (!active) {
          const result = await inbox.unwatch(idOrUrl);
          return successResult({ active: false, ...result });
        }
        const conversation = await inbox.watch(idOrUrl);
        return successResult({ active: true, conversation });
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_wait_for_messages",
    {
      title: "Wait for new Xianyu seller messages",
      description:
        "Long-poll the local inbox for unacknowledged seller messages collected by the background watcher. " +
        "Returns as soon as a matching message is pending, or status=timeout after timeoutSeconds. Waiting does " +
        "not consume messages; acknowledge processed messages with xianyu_ack_messages.",
      inputSchema: {
        idOrUrl: z
          .string()
          .trim()
          .min(1)
          .optional()
          .describe("Optional Xianyu item id or url to only wait for one conversation"),
        timeoutSeconds: z
          .number()
          .int()
          .min(1)
          .max(120)
          .default(30)
          .describe("How long to wait before returning timeout, 1-120 seconds, defaults to 30"),
        limit: z
          .number()
          .int()
          .min(1)
          .max(100)
          .default(20)
          .describe("Maximum pending messages to return, 1-100, defaults to 20"),
      },
      outputSchema: waitForMessagesOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: true },
    },
    async ({ idOrUrl, timeoutSeconds, limit }) => {
      try {
        const result = await inbox.waitForMessages({
          idOrUrl,
          timeoutMs: timeoutSeconds * 1000,
          limit,
        });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_read_inbox",
    {
      title: "Read pending Xianyu messages",
      description:
        "Return unacknowledged seller messages collected by the background watcher without waiting. Messages stay " +
        "pending until acknowledged with xianyu_ack_messages.",
      inputSchema: {
        idOrUrl: z
          .string()
          .trim()
          .min(1)
          .optional()
          .describe("Optional Xianyu item id or url to filter one conversation"),
        limit: z
          .number()
          .int()
          .min(1)
          .max(200)
          .default(50)
          .describe("Maximum pending messages to return, 1-200, defaults to 50"),
      },
      outputSchema: readInboxOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: false },
    },
    async ({ idOrUrl, limit }) => {
      try {
        const result = await inbox.readInbox({ idOrUrl, limit });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_ack_messages",
    {
      title: "Acknowledge Xianyu inbox messages",
      description:
        "Mark inbox messages as handled by message ids and/or by conversation. Acknowledged messages are no longer " +
        "returned by wait/read tools but remain stored in the inbox file.",
      inputSchema: {
        ids: z
          .array(z.string().trim().min(1))
          .optional()
          .describe("Inbox message ids to acknowledge"),
        idOrUrl: z
          .string()
          .trim()
          .min(1)
          .optional()
          .describe("Acknowledge every pending message in this conversation (item id or url)"),
      },
      outputSchema: ackMessagesOutputSchema,
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    },
    async ({ ids, idOrUrl }) => {
      try {
        const result = await inbox.ackMessages({ ids, idOrUrl });
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  server.registerTool(
    "xianyu_watch_status",
    {
      title: "Get Xianyu watcher status",
      description:
        "Report the background watcher status and inbox state: whether polling is running, poll interval, " +
        "watched conversation capacity, per-conversation lastPolledAt and lastError, and the pending message count.",
      inputSchema: {},
      outputSchema: watchStatusOutputSchema,
      annotations: { readOnlyHint: true, openWorldHint: false },
    },
    async () => {
      try {
        const result = await inbox.status();
        return successResult(result);
      } catch (error) {
        return failureResult(error);
      }
    },
  );

  return server;
}

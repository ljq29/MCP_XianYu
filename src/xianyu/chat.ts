import { normalizeText } from "./search.js";

export type MessageStatus = "unread" | "delivered" | "read";

export interface ChatMessage {
  sender: "me" | "seller" | "unknown";
  text: string;
  time: string | null;
  status?: MessageStatus;
  messageId?: string;
}

export interface ItemChatResult {
  itemId: string;
  sellerId: string | null;
  sellerName: string | null;
  conversationId: string | null;
  url: string;
  messages: ChatMessage[];
  fetchedAt: string;
}

export interface SendServerAck {
  method: string;
  url: string;
  httpStatus: number | null;
  ok: boolean | null;
  messageId: string | null;
  responseSnippet: string | null;
}

export interface SendReceipt {
  basis: "dom" | "dom+server";
  inputCleared: boolean;
  messageAppeared: boolean;
  deliveryStatus: MessageStatus | "sent" | null;
  messageId: string | null;
  serverAck: SendServerAck | null;
}

export interface SendChatMessageResult {
  itemId: string;
  sellerId: string | null;
  sellerName: string | null;
  conversationId: string | null;
  sent: true;
  message: string;
  sentAt: string;
  receipt: SendReceipt;
}

export interface RawChatMessage {
  text?: unknown;
  content?: unknown;
  message?: unknown;
  sender?: unknown;
  direction?: unknown;
  side?: unknown;
  from?: unknown;
  role?: unknown;
  isSelf?: unknown;
  self?: unknown;
  isMine?: unknown;
  mine?: unknown;
  outgoing?: unknown;
  time?: unknown;
  timeText?: unknown;
  timestamp?: unknown;
  createdAt?: unknown;
  date?: unknown;
  status?: unknown;
  deliveryStatus?: unknown;
  readStatus?: unknown;
  messageId?: unknown;
  message_id?: unknown;
  msgId?: unknown;
  [key: string]: unknown;
}

export interface RawChatData {
  sellerId?: unknown;
  sellerName?: unknown;
  conversationId?: unknown;
  url?: unknown;
  messages?: Array<RawChatMessage | string> | null;
  sent?: unknown;
  inputCleared?: unknown;
  messageAppeared?: unknown;
  deliveryStatus?: unknown;
  messageId?: unknown;
  serverAck?: unknown;
  [key: string]: unknown;
}

export interface RawChatOk {
  status: "ok";
  requestedId: string;
  data: RawChatData;
}

export interface RawChatUnavailable {
  status: "blocked" | "missing";
  requestedId: string;
  reason: string;
}

export interface RawChatUnconfirmed {
  status: "unconfirmed";
  requestedId: string;
  reason: string;
  detail?: Record<string, unknown>;
}

export type RawChatResponse = RawChatOk | RawChatUnavailable | RawChatUnconfirmed;

const CONVERSATION_PARAMS = ["conversationId", "cid", "chatId"];
const SENDER_FIELDS = [
  "sender",
  "direction",
  "side",
  "from",
  "role",
  "isSelf",
  "self",
  "isMine",
  "mine",
  "outgoing",
];
const TEXT_FIELDS = ["text", "content", "message"];
const TIME_FIELDS = ["time", "timeText", "timestamp", "createdAt", "date"];
const MAX_CHAT_LIMIT = 200;

function asRecord(value: unknown): Record<string, unknown> | null {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function cleanMessageText(value: string): string {
  return value
    .replace(/[\u200B-\u200D\uFEFF]/g, "")
    .replace(/\r\n?/g, "\n")
    .replace(/\s+/g, " ")
    .trim();
}

function normalizeSellerId(value: unknown): string | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    return String(value);
  }
  if (typeof value !== "string") {
    return null;
  }
  const trimmed = value.trim();
  return trimmed === "" ? null : trimmed;
}

function normalizeConversationId(value: unknown): string | null {
  return normalizeSellerId(value);
}

function normalizeChatUrl(value: unknown): string {
  if (typeof value !== "string" || value.trim() === "") {
    return "";
  }
  try {
    const url = new URL(value.trim());
    if (url.protocol !== "http:" && url.protocol !== "https:") {
      return "";
    }
    return url.href;
  } catch {
    return "";
  }
}

function conversationIdFromUrl(url: string): string | null {
  if (url === "") {
    return null;
  }
  try {
    const parsed = new URL(url);
    for (const name of CONVERSATION_PARAMS) {
      const value = parsed.searchParams.get(name);
      if (value !== null && value.trim() !== "") {
        return value.trim();
      }
    }
  } catch {
    // Fall through to the loose query match below.
  }
  for (const name of CONVERSATION_PARAMS) {
    const match = new RegExp(`[?&#]${name}=([^&#]+)`).exec(url);
    if (match?.[1] !== undefined) {
      try {
        return decodeURIComponent(match[1]);
      } catch {
        return match[1];
      }
    }
  }
  return null;
}

function senderFromHint(value: unknown): ChatMessage["sender"] | null {
  if (value === true) {
    return "me";
  }
  if (value === false) {
    return "seller";
  }
  if (typeof value === "number") {
    return value === 1 ? "me" : value === 0 ? "seller" : null;
  }
  if (typeof value !== "string") {
    return null;
  }
  const token = value.trim().toLowerCase();
  if (token === "") {
    return null;
  }
  if (/^(?:me|self|mine|own|outgoing|out|sent|right|true|1)$/.test(token)) {
    return "me";
  }
  if (/^(?:seller|other|them|incoming|in|received|left|false|0|peer|friend)$/.test(token)) {
    return "seller";
  }
  return null;
}

function readSender(record: Record<string, unknown>): ChatMessage["sender"] {
  for (const field of SENDER_FIELDS) {
    const sender = senderFromHint(record[field]);
    if (sender !== null) {
      return sender;
    }
  }
  return "unknown";
}

function readMessageText(record: Record<string, unknown>): string {
  for (const field of TEXT_FIELDS) {
    const value = record[field];
    if (typeof value === "string") {
      const text = cleanMessageText(value);
      if (text !== "") {
        return text;
      }
    }
  }
  return "";
}

function readMessageTime(record: Record<string, unknown>): string | null {
  for (const field of TIME_FIELDS) {
    const value = record[field];
    if (typeof value === "string") {
      const time = normalizeText(value);
      if (time !== "") {
        return time;
      }
    }
  }
  return null;
}

const STATUS_FIELDS = ["status", "deliveryStatus", "readStatus"];

function normalizeMessageStatus(value: unknown): MessageStatus | null {
  if (typeof value !== "string") {
    return null;
  }
  const token = value.trim().toLowerCase();
  if (token === "") {
    return null;
  }
  if (/^(?:read|已读)$/.test(token)) {
    return "read";
  }
  if (/^(?:delivered|已送达|送达)$/.test(token)) {
    return "delivered";
  }
  if (/^(?:unread|未读)$/.test(token)) {
    return "unread";
  }
  return null;
}

function readMessageStatus(record: Record<string, unknown>): MessageStatus | null {
  for (const field of STATUS_FIELDS) {
    const status = normalizeMessageStatus(record[field]);
    if (status !== null) {
      return status;
    }
  }
  return null;
}

function readMessageId(value: unknown): string | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    return String(value);
  }
  if (typeof value === "string") {
    const trimmed = normalizeText(value);
    return trimmed === "" ? null : trimmed;
  }
  return null;
}

function readRecordMessageId(record: Record<string, unknown>): string | null {
  for (const field of ["messageId", "message_id", "msgId"]) {
    const id = readMessageId(record[field]);
    if (id !== null) {
      return id;
    }
  }
  return null;
}

export function parseChatData(
  requestedId: string,
  data: RawChatData,
  fetchedAt: string,
): ItemChatResult {
  const source = asRecord(data) ?? {};
  const sellerId = normalizeSellerId(source.sellerId);
  const sellerName = normalizeText(source.sellerName) || null;
  const url = normalizeChatUrl(source.url);
  const messages: ChatMessage[] = [];

  const rawMessages = Array.isArray(source.messages) ? source.messages : [];
  for (const raw of rawMessages) {
    if (typeof raw === "string") {
      const text = cleanMessageText(raw);
      if (text !== "") {
        messages.push({ sender: "unknown", text, time: null });
      }
      continue;
    }
    const record = asRecord(raw);
    if (record === null) {
      continue;
    }
    const text = readMessageText(record);
    if (text === "") {
      continue;
    }
    const message: ChatMessage = {
      sender: readSender(record),
      text,
      time: readMessageTime(record),
    };
    const status = readMessageStatus(record);
    if (status !== null) {
      message.status = status;
    }
    const messageId = readRecordMessageId(record);
    if (messageId !== null) {
      message.messageId = messageId;
    }
    messages.push(message);
  }

  return {
    itemId: requestedId,
    sellerId,
    sellerName,
    conversationId:
      normalizeConversationId(source.conversationId) ??
      conversationIdFromUrl(url) ??
      sellerId,
    url,
    messages,
    fetchedAt,
  };
}

const SEND_ACK_URL_RE = /(?:^|[\/_.?&-])(?:send|sendmsg|sendmessage|send_message|send_msg|send-msg|send-message)(?:[\/_.?&-]|$)/i;
const SEND_ACK_METHOD_RE = /^(?:POST|PUT|PATCH)$/;

function parseServerAck(value: unknown): SendServerAck | null {
  const record = asRecord(value);
  if (record === null) {
    return null;
  }
  const url = typeof record.url === "string" ? record.url.trim().slice(0, 500) : "";
  if (url === "" || !SEND_ACK_URL_RE.test(url)) {
    return null;
  }
  const method = typeof record.method === "string" && record.method.trim() !== ""
    ? record.method.trim().toUpperCase()
    : "POST";
  if (!SEND_ACK_METHOD_RE.test(method)) {
    return null;
  }
  const httpStatus =
    typeof record.httpStatus === "number" && Number.isFinite(record.httpStatus)
      ? Math.trunc(record.httpStatus)
      : null;
  if (httpStatus === null || httpStatus < 200 || httpStatus >= 300) {
    return null;
  }
  if (record.ok === false) {
    return null;
  }
  const ok = typeof record.ok === "boolean" ? record.ok : null;
  const messageId = readMessageId(record.messageId);
  const responseSnippet =
    typeof record.responseSnippet === "string" && record.responseSnippet.trim() !== ""
      ? record.responseSnippet.slice(0, 1000)
      : null;

  return { method, url, httpStatus, ok, messageId, responseSnippet };
}

export function parseSentMessage(
  requestedId: string,
  data: RawChatData,
  message: string,
  sentAt: string,
): SendChatMessageResult {
  if (typeof message !== "string" || message.trim() === "") {
    throw new Error("sent message must be a non-empty string");
  }
  const source = asRecord(data) ?? {};
  if (source.sent !== true) {
    throw new Error("sent message was not confirmed as sent");
  }
  const inputCleared = source.inputCleared === true;
  const messageAppeared = source.messageAppeared === true;
  if (!inputCleared || !messageAppeared) {
    throw new Error("sent message confirmation requires inputCleared and messageAppeared to both be true");
  }
  const sellerId = normalizeSellerId(source.sellerId);
  const url = normalizeChatUrl(source.url);
  const serverAck = parseServerAck(source.serverAck);
  const rawDeliveryStatus = normalizeMessageStatus(source.deliveryStatus);
  const deliveryStatus =
    rawDeliveryStatus ??
    (source.deliveryStatus === "sent" ? "sent" : messageAppeared ? "sent" : null);
  const messageId =
    readMessageId(source.messageId) ??
    serverAck?.messageId ??
    null;

  return {
    itemId: requestedId,
    sellerId,
    sellerName: normalizeText(source.sellerName) || null,
    conversationId:
      normalizeConversationId(source.conversationId) ??
      conversationIdFromUrl(url) ??
      sellerId,
    sent: true,
    message,
    sentAt,
    receipt: {
      basis: serverAck === null ? "dom" : "dom+server",
      inputCleared,
      messageAppeared,
      deliveryStatus,
      messageId,
      serverAck,
    },
  };
}

function requireItemId(id: string): string {
  const value = typeof id === "string" ? id.trim() : "";
  if (value === "") {
    throw new Error("item id must be a non-empty string");
  }
  return value;
}

function requireMessage(text: string): string {
  if (typeof text !== "string" || text.trim() === "") {
    throw new Error("chat message must be a non-empty string");
  }
  return text;
}

function normalizeLimit(limit: number): number {
  if (!Number.isFinite(limit)) {
    return 50;
  }
  const value = Math.floor(limit);
  if (value < 1) {
    return 1;
  }
  return Math.min(value, MAX_CHAT_LIMIT);
}

export interface ChatScriptOptions {
  pageLabel?: string;
  conversationId?: string;
}

const DEFAULT_PAGE_LABEL = "p2";
const PAGE_LABEL_RE = /^[A-Za-z][A-Za-z0-9_-]{0,31}$/;

function normalizePageLabel(value: unknown): string {
  if (value === undefined) {
    return DEFAULT_PAGE_LABEL;
  }
  if (typeof value !== "string" || !PAGE_LABEL_RE.test(value)) {
    throw new Error("chat pageLabel must be a short safe identifier");
  }
  return value;
}

function normalizeConversationOption(value: unknown): string | undefined {
  if (value === undefined) {
    return undefined;
  }
  if (typeof value !== "string") {
    throw new Error("conversationId must be a non-empty string");
  }
  const trimmed = value.trim();
  if (trimmed === "" || trimmed.length > 256 || /[\r\n\u0000]/.test(trimmed)) {
    throw new Error("conversationId must be a non-empty safe string");
  }
  return trimmed;
}

function buildPreamble(input: {
  id: string;
  limit: number;
  text?: string;
  pageLabel: string;
  conversationId?: string;
}): string {
  const scriptInput: Record<string, unknown> = { id: input.id, limit: input.limit };
  if (input.text !== undefined) {
    scriptInput.text = input.text;
  }
  if (input.conversationId !== undefined) {
    scriptInput.conversationId = input.conversationId;
  }
  return String.raw`
const INPUT = ${JSON.stringify(scriptInput)};
const ITEM_URL = "https://www.goofish.com/item?id=" + encodeURIComponent(INPUT.id);
const CONVERSATION_ID = typeof INPUT.conversationId === "string" && INPUT.conversationId !== "" ? INPUT.conversationId : null;
const IM_URL = CONVERSATION_ID ? "https://www.goofish.com/im?conversationId=" + encodeURIComponent(CONVERSATION_ID) : "";
const ITEM_MAIN = '[class*="item-main-info--"]';
const CHAT_ENTRY = 'text="聊一聊"';
const CHAT_ENTRY_FALLBACK = 'css=[class*="item-main-info--"] :text-is("聊一聊")';
const MESSAGE_CANDIDATES = '[class*="msg-text-card"], [class*="message-item"], [class*="msg-item"], [class*="message-bubble"], [class*="message-content"], [class*="msg-content"], [class*="bubble"], [data-message-id], [data-testid*="message-item"], [data-role="message"]';
const SEND_ACK_URL_RE = /(?:^|[\/_.?&-])(?:send|sendmsg|sendmessage|send_message|send_msg|send-msg|send-message)(?:[\/_.?&-]|$)/i;
const TIMEOUT_MS = 30000;
const PAGE_WAIT_MS = 15000;
const POPUP_VERIFY_MS = 5000;
const ITEM_PARAM_NAMES = ["itemId", "item_id", "itemid"];
const BLOCKED_RE = /请完成.{0,10}验证|访问受限|安全验证|登录后查看|扫码登录|请先登录|请登录|身份验证|验证码|暂无权限|无权限|没有权限/;
const MISSING_RE = /宝贝不存在|宝贝被删掉|商品不存在|商品已失效|商品已下架|该商品已下架|已售出|已售罄|卖光了|无法购买|查询商品信息失败|会话不存在|对话不存在|聊天不存在|无法发起聊天|对方.{0,8}(?:无法|不能).{0,8}(?:接收|聊天)/;

const page = await getPage(__CHAT_PAGE_LABEL__);

function describe(error) {
  return error && error.message ? String(error.message) : String(error);
}

function flat(value) {
  return String(value == null ? "" : value).replace(/\s+/g, " ").trim();
}

async function pageProbe(target) {
  return await target.evaluate(() => ({
    url: location.href,
    title: document.title,
    text: document.body ? (document.body.innerText || "").slice(0, 4000) : "",
  }));
}

async function hasChatSurface(target) {
  return await target.evaluate(() => !!document.querySelector('textarea, [contenteditable="true"], [class*="message-item"], [class*="msg-item"], [class*="bubble"]'));
}

async function readChat(target, limit) {
  return await target.evaluate((args) => {
    const clean = (value) => (value == null ? "" : String(value))
      .replace(/[\u200b-\u200d\ufeff]/g, "")
      .replace(/\s+/g, " ")
      .trim();
    const bodyText = document.body ? (document.body.innerText || "") : "";
    const blocked = /请完成.{0,10}验证|访问受限|安全验证|登录后查看|扫码登录|请先登录|请登录|身份验证|验证码|暂无权限|无权限|没有权限/.test(bodyText);
    const missing = /宝贝不存在|宝贝被删掉|商品不存在|商品已失效|商品已下架|该商品已下架|已售出|已售罄|卖光了|无法购买|查询商品信息失败|会话不存在|对话不存在|聊天不存在|无法发起聊天|对方.{0,8}(?:无法|不能).{0,8}(?:接收|聊天)/.test(bodyText);
    const visible = (element) => {
      if (!element || typeof element.getBoundingClientRect !== "function") {
        return false;
      }
      const rect = element.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) {
        return false;
      }
      const style = window.getComputedStyle(element);
      return style.display !== "none" && style.visibility !== "hidden";
    };
    const textareas = [];
    for (const element of document.querySelectorAll("textarea")) {
      if (visible(element) && !element.disabled && !element.readOnly) {
        textareas.push(element);
      }
    }
    const editables = [];
    for (const element of document.querySelectorAll('[contenteditable="true"]')) {
      if (visible(element)) {
        editables.push(element);
      }
    }
    const inputElement = textareas.length === 1
      ? textareas[0]
      : (textareas.length === 0 && editables.length === 1 ? editables[0] : null);
    const input = inputElement === null
      ? { kind: "none", count: textareas.length + editables.length, value: "" }
      : {
          kind: inputElement.tagName === "TEXTAREA" || inputElement.tagName === "INPUT" ? "textarea" : "contenteditable",
          count: 1,
          value: inputElement.tagName === "TEXTAREA" || inputElement.tagName === "INPUT"
            ? String(inputElement.value || "")
            : String(inputElement.innerText != null ? inputElement.innerText : inputElement.textContent || ""),
        };
    const rejected = (element) => {
      if (element.closest('textarea, input, [contenteditable="true"]')) {
        return true;
      }
      if (element.querySelector('textarea, input, [contenteditable="true"]')) {
        return true;
      }
      return element.closest('header, nav, aside, footer, [class*="header"], [class*="navbar"], [class*="toolbar"], [class*="editor"], [class*="send-box"], [class*="input-box"], [class*="sidebar"], [class*="conversation-list"], [class*="session-list"], [class*="contact-list"], [class*="friend-list"]') !== null;
    };
    const candidateInfo = (element) => {
      const clone = element.cloneNode(true);
      for (const node of clone.querySelectorAll('time, [class*="time"], [datetime], [data-time], img, svg, [class*="avatar"]')) {
        node.remove();
      }
      let text = clean(clone.textContent);
      let status = null;
      const match = /(已读|未读|已送达|送达)$/.exec(text);
      if (match) {
        status = match[1] === "已读" ? "read" : (match[1] === "未读" ? "unread" : "delivered");
        text = text.slice(0, text.length - match[0].length).trim();
      }
      return { text: text, status: status };
    };
    const candidateText = (element) => candidateInfo(element).text;
    const messageIdOf = (element) => {
      let node = element;
      for (let depth = 0; node && node !== document.body && depth < 4; depth += 1, node = node.parentElement) {
        for (const name of ["data-message-id", "data-msg-id", "data-mid"]) {
          const value = node.getAttribute ? node.getAttribute(name) : null;
          if (value && String(value).trim() !== "") {
            return String(value).trim();
          }
        }
      }
      return null;
    };
    const all = [];
    for (const element of document.querySelectorAll(args.candidates)) {
      if (rejected(element) || !visible(element)) {
        continue;
      }
      if (candidateText(element) === "") {
        continue;
      }
      all.push(element);
    }
    let chosen = all.filter((element) => !all.some((other) => other !== element && other.contains(element)));
    if (chosen.length === 0) {
      chosen = all;
    }
    if (chosen.length === 1 && all.length > 1 && clean(chosen[0].textContent).length > 600) {
      chosen = all.filter((element) => !all.some((other) => other !== element && element.contains(other)));
    }
    const senderOf = (element) => {
      const hints = [];
      let node = element;
      for (let depth = 0; node && node !== document.body && depth < 3; depth += 1, node = node.parentElement) {
        if (node.className && typeof node.className === "string") {
          hints.push(node.className);
        }
        for (const name of ["data-self", "data-direction", "data-side", "data-owner", "data-from", "data-role", "data-sender", "data-is-self", "aria-label"]) {
          const value = node.getAttribute ? node.getAttribute(name) : null;
          if (value) {
            hints.push(value);
          }
        }
      }
      const hint = hints.join(" ").toLowerCase();
      if (/(?:^|[^a-z])(?:self|outgoing|right|mine|own|me)(?:[^a-z]|$)/.test(hint)) {
        return "me";
      }
      if (/(?:^|[^a-z])(?:other|incoming|left|seller|them|friend)(?:[^a-z]|$)/.test(hint)) {
        return "seller";
      }
      return "unknown";
    };
    const messages = [];
    for (const element of chosen) {
      const info = candidateInfo(element);
      const text = info.text;
      if (text === "" || /^(?:昨天|今天|前天|\d{1,2}月\d{1,2}日)?\s*\d{1,2}:\d{2}$/.test(text)) {
        continue;
      }
      const timeNode = element.querySelector('time, [class*="time"], [datetime], [data-time]');
      let time = null;
      if (timeNode) {
        const attr = timeNode.getAttribute("datetime") || timeNode.getAttribute("data-time") || "";
        time = clean(attr || timeNode.textContent) || null;
      }
      const message = { sender: senderOf(element), text: text, time: time };
      if (info.status) {
        message.status = info.status;
      }
      const messageId = messageIdOf(element);
      if (messageId) {
        message.messageId = messageId;
      }
      messages.push(message);
    }
    const limited = args.limit > 0 ? messages.slice(-args.limit) : messages;
    return {
      url: location.href,
      title: document.title,
      blocked: blocked,
      missing: missing,
      input: input,
      messages: limited,
    };
  }, { limit: limit, candidates: MESSAGE_CANDIDATES });
}

async function readInputValue(target, selector) {
  return await target.evaluate((selector) => {
    const element = document.querySelector(selector);
    if (!element) {
      return "";
    }
    if (element.tagName === "TEXTAREA" || element.tagName === "INPUT") {
      return String(element.value || "");
    }
    return String(element.innerText != null ? element.innerText : element.textContent || "");
  }, selector);
}

function isGoofishHostname(hostname) {
  const host = String(hostname == null ? "" : hostname).toLowerCase();
  return host === "goofish.com" || host.endsWith(".goofish.com");
}

function parseGoofishUrl(rawUrl, baseUrl) {
  try {
    const parsed = typeof baseUrl === "string" && baseUrl !== ""
      ? new URL(rawUrl, baseUrl)
      : new URL(rawUrl);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
      return null;
    }
    if (!isGoofishHostname(parsed.hostname)) {
      return null;
    }
    return parsed;
  } catch (error) {
    return null;
  }
}

function isGoofishUrl(rawUrl, baseUrl) {
  return parseGoofishUrl(rawUrl, baseUrl) !== null;
}

function collectItemIdsFromUrl(parsed) {
  const found = [];
  const collect = (params) => {
    for (const name of ITEM_PARAM_NAMES) {
      const values = typeof params.getAll === "function" ? params.getAll(name) : [params.get(name)];
      for (const value of values) {
        if (value === null || value === undefined) {
          continue;
        }
        const trimmed = String(value).trim();
        if (trimmed !== "") {
          found.push(trimmed);
        }
      }
    }
  };
  collect(parsed.searchParams);
  if (parsed.hash && parsed.hash.indexOf("?") !== -1) {
    try {
      collect(new URLSearchParams(parsed.hash.slice(parsed.hash.indexOf("?") + 1)));
    } catch (error) {
      // Ignore malformed hash queries.
    }
  }
  return found;
}

function itemEvidenceFromUrl(url) {
  if (typeof url !== "string" || url.trim() === "") {
    return "unknown";
  }
  let parsed = null;
  try {
    parsed = new URL(url);
  } catch (error) {
    return "unknown";
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return "unknown";
  }
  if (!isGoofishHostname(parsed.hostname)) {
    return "mismatch";
  }
  const found = collectItemIdsFromUrl(parsed);
  if (found.length === 0) {
    return "unknown";
  }
  if (found.some((value) => value !== INPUT.id)) {
    return "mismatch";
  }
  return "match";
}

async function pageItemEvidence(target) {
  let url = "";
  try {
    url = String(await target.url());
  } catch (error) {
    url = "";
  }
  const fromUrl = itemEvidenceFromUrl(url);
  if (fromUrl === "mismatch") {
    return { status: "mismatch", url: url };
  }
  let dom = null;
  try {
    dom = await target.evaluate((itemId) => {
      const goofishHost = (hostname) => {
        const host = String(hostname == null ? "" : hostname).toLowerCase();
        return host === "goofish.com" || host.endsWith(".goofish.com");
      };
      const allowedUrl = (rawUrl, baseUrl) => {
        try {
          const parsed = baseUrl ? new URL(rawUrl, baseUrl) : new URL(rawUrl);
          if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
            return null;
          }
          if (!goofishHost(parsed.hostname)) {
            return null;
          }
          return parsed;
        } catch (error) {
          return null;
        }
      };
      const collectIds = (parsed) => {
        const found = [];
        const collect = (params) => {
          for (const name of ["itemId", "item_id", "itemid"]) {
            const values = typeof params.getAll === "function" ? params.getAll(name) : [params.get(name)];
            for (const value of values) {
              const trimmed = String(value == null ? "" : value).trim();
              if (trimmed !== "") {
                found.push(trimmed);
              }
            }
          }
        };
        collect(parsed.searchParams);
        if (parsed.hash && parsed.hash.indexOf("?") !== -1) {
          try {
            collect(new URLSearchParams(parsed.hash.slice(parsed.hash.indexOf("?") + 1)));
          } catch (error) {
            // Ignore malformed hash queries.
          }
        }
        return found;
      };
      const pageUrl = allowedUrl(location.href);
      if (!pageUrl) {
        return { allowed: false, match: false, conflict: false };
      }
      let match = false;
      let conflict = false;
      const urlIds = collectIds(pageUrl);
      if (urlIds.some((value) => value !== itemId)) {
        conflict = true;
      }
      if (urlIds.length > 0 && urlIds.every((value) => value === itemId)) {
        match = true;
      }
      const dataIds = [];
      for (const element of document.querySelectorAll("[data-item-id], [data-itemid]")) {
        const value = String(element.getAttribute("data-item-id") || element.getAttribute("data-itemid") || "").trim();
        if (value !== "") {
          dataIds.push(value);
        }
      }
      if (dataIds.some((value) => value !== itemId)) {
        conflict = true;
      }
      if (dataIds.length > 0 && dataIds.every((value) => value === itemId)) {
        match = true;
      }
      for (const anchor of document.querySelectorAll("a[href]")) {
        const parsed = allowedUrl(anchor.href, location.href);
        if (!parsed) {
          continue;
        }
        const ids = collectIds(parsed);
        if (/(?:^|\/)item(?:\/|$)/.test(parsed.pathname)) {
          const id = parsed.searchParams.get("id");
          if (id && id.trim() !== "") {
            ids.push(id.trim());
          }
        }
        if (ids.some((value) => value === itemId)) {
          match = true;
        }
      }
      return { allowed: true, match: match, conflict: conflict };
    }, INPUT.id);
  } catch (error) {
    dom = null;
  }
  if (dom === null) {
    return { status: fromUrl === "match" ? "match" : "unknown", url: url };
  }
  if (!dom.allowed || dom.conflict) {
    return { status: "mismatch", url: url };
  }
  if (fromUrl === "match" || dom.match) {
    return { status: "match", url: url };
  }
  return { status: "unknown", url: url };
}
async function verifyPopupPage(candidate) {
  const deadline = Date.now() + POPUP_VERIFY_MS;
  while (Date.now() < deadline) {
    const evidence = await pageItemEvidence(candidate);
    if (evidence.status === "match") {
      return candidate;
    }
    if (evidence.status === "mismatch") {
      throw new Error("Xianyu chat page belongs to a different item than " + INPUT.id);
    }
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
  throw new Error("Xianyu chat page could not be verified for item " + INPUT.id);
}

async function findChatPage(receipt, itemPageUrl) {
  const popup = receipt && Array.isArray(receipt.popups)
    ? receipt.popups.find((item) => item && item.label)
    : null;
  if (popup) {
    return await verifyPopupPage(task.page(popup.label));
  }

  const deadline = Date.now() + PAGE_WAIT_MS;
  while (Date.now() < deadline) {
    for (const candidate of await task.pages()) {
      if (candidate.label === page.label) {
        continue;
      }
      let candidateUrl = "";
      try {
        candidateUrl = await candidate.url();
      } catch (error) {
        candidateUrl = "";
      }
      if (!/(?:im|chat|message)/i.test(candidateUrl)) {
        continue;
      }
      const evidence = await pageItemEvidence(candidate);
      if (evidence.status === "match") {
        return candidate;
      }
    }
    for (const tab of await task.tabs()) {
      if (tab.label || tab.openedBy === "user" || tab.openedBy === "unknown") {
        continue;
      }
      if (!/(?:im|chat|message)/i.test(String(tab.url || ""))) {
        continue;
      }
      if (itemEvidenceFromUrl(String(tab.url || "")) === "mismatch") {
        continue;
      }
      const adopted = await task.adopt(tab.page);
      const evidence = await pageItemEvidence(adopted);
      if (evidence.status === "match") {
        return adopted;
      }
    }
    let current = "";
    try {
      current = await page.url();
    } catch (error) {
      current = "";
    }
    if (current !== itemPageUrl && /(?:im|chat)/i.test(current)) {
      const evidence = await pageItemEvidence(page);
      if (evidence.status === "match") {
        return page;
      }
    }
    await new Promise((resolve) => setTimeout(resolve, 300));
  }

  try {
    if (await hasChatSurface(page)) {
      const evidence = await pageItemEvidence(page);
      if (evidence.status === "match") {
        return page;
      }
    }
  } catch (error) {
    // Fall through to null below.
  }
  return null;
}
async function openChatByConversation() {
  const expected = CONVERSATION_ID;
  try {
    await page.goto(IM_URL, { timeout: 45000 });
  } catch (error) {
    const message = describe(error);
    if (!/timed?\s*out|timeout/i.test(message)) {
      throw error;
    }
  }
  const deadline = Date.now() + PAGE_WAIT_MS;
  while (Date.now() < deadline) {
    let current = "";
    try {
      current = await page.url();
    } catch (error) {
      current = "";
    }
    if (isGoofishUrl(current) && conversationIdOf(current, null) === expected) {
      try {
        const probe = await pageProbe(page);
        if (BLOCKED_RE.test(probe.text) || MISSING_RE.test(probe.text) || await hasChatSurface(page)) {
          break;
        }
      } catch (error) {
        // Keep waiting for the chat page to render.
      }
    }
    await new Promise((resolve) => setTimeout(resolve, 300));
  }
  let currentUrl = "";
  try {
    currentUrl = await page.url();
  } catch (error) {
    currentUrl = "";
  }
  if (!isGoofishUrl(currentUrl) || conversationIdOf(currentUrl, null) !== expected) {
    throw new Error("Xianyu chat did not open the requested conversation on goofish.com " + expected);
  }
  const state = await readChat(page, INPUT.limit);
  if (state.blocked) {
    return { ok: false, status: "blocked", reason: "login or verification required" };
  }
  if (state.missing) {
    return { ok: false, status: "missing", reason: "item or conversation unavailable" };
  }
  if (state.input.count === 0 && state.messages.length === 0) {
    const probe = await pageProbe(page);
    if (BLOCKED_RE.test(probe.text)) {
      return { ok: false, status: "blocked", reason: "login or verification required" };
    }
    if (MISSING_RE.test(probe.text)) {
      return { ok: false, status: "missing", reason: "item or conversation unavailable" };
    }
    throw new Error("Xianyu chat rendered neither an input nor a message area within 30s");
  }
  return { ok: true, chat: page, seller: { sellerId: null, sellerName: null } };
}

async function openChat() {
  if (CONVERSATION_ID) {
    return await openChatByConversation();
  }
  try {
    await page.goto(ITEM_URL, { timeout: 45000 });
  } catch (error) {
    const message = describe(error);
    if (!/timed?\s*out|timeout/i.test(message)) {
      throw error;
    }
  }

  try {
    await page.waitForFunction((selector) => {
      if (document.querySelector(selector)) {
        return true;
      }
      const body = document.body ? document.body.innerText || "" : "";
      return /宝贝被删掉|不存在|已下架|已售出|请完成.{0,10}验证|扫码登录|请先登录/.test(body);
    }, ITEM_MAIN, { timeout: TIMEOUT_MS });
  } catch (error) {
    // Fall through to the probe below.
  }

  const itemPageUrl = await page.url();
  const hasMain = await page.evaluate((selector) => !!document.querySelector(selector), ITEM_MAIN);
  if (!hasMain) {
    const state = await pageProbe(page);
    if (BLOCKED_RE.test(state.text)) {
      return { ok: false, status: "blocked", reason: "login or verification required" };
    }
    return { ok: false, status: "missing", reason: "item deleted or unavailable" };
  }

  const itemState = await pageProbe(page);
  if (BLOCKED_RE.test(itemState.text)) {
    return { ok: false, status: "blocked", reason: "login or verification required" };
  }

  const seller = await page.evaluate(() => {
    const clean = (value) => (value == null ? "" : String(value)).replace(/\s+/g, " ").trim();
    const root = document.querySelector('[class*="item-user-container--"]') || document.querySelector('[class*="item-user-container"]');
    const link = (root && root.querySelector('a[href*="userId="]')) || document.querySelector('a[href*="userId="]');
    let sellerId = null;
    if (link) {
      try {
        sellerId = new URL(link.href, location.href).searchParams.get("userId");
      } catch (error) {
        sellerId = null;
      }
    }
    if (!sellerId && root) {
      sellerId = root.getAttribute("data-user-id");
    }
    let sellerName = null;
    if (root) {
      for (const selector of ['[class*="item-user-info-nick--"]', '[class*="user-nick"]', '[class*="nick"]', '[class*="user-name"]']) {
        const node = root.querySelector(selector);
        const value = node ? clean(node.textContent) : "";
        if (value !== "") {
          sellerName = value;
          break;
        }
      }
    }
    return {
      sellerId: sellerId ? String(sellerId).trim() || null : null,
      sellerName: sellerName,
    };
  });

  let receipt = null;
  let clickError = null;
  try {
    receipt = await page.click(CHAT_ENTRY, { timeout: 10000 });
  } catch (error) {
    clickError = error;
    try {
      receipt = await page.click(CHAT_ENTRY_FALLBACK, { timeout: 10000 });
      clickError = null;
    } catch (fallbackError) {
      clickError = fallbackError;
    }
  }

  if (clickError !== null) {
    const state = await pageProbe(page);
    if (BLOCKED_RE.test(state.text)) {
      return { ok: false, status: "blocked", reason: "login or verification required" };
    }
    if (MISSING_RE.test(state.text)) {
      return { ok: false, status: "missing", reason: "item or conversation unavailable" };
    }
    return { ok: false, status: "missing", reason: "chat entry not found" };
  }

  if (receipt && receipt.dialog) {
    try {
      await page.dismissDialog();
    } catch (error) {
      // The dialog may already be gone.
    }
    return { ok: false, status: "blocked", reason: "login or verification required" };
  }

  const chat = await findChatPage(receipt, itemPageUrl);
  if (chat === null) {
    const state = await pageProbe(page);
    if (BLOCKED_RE.test(state.text)) {
      return { ok: false, status: "blocked", reason: "login or verification required" };
    }
    if (MISSING_RE.test(state.text)) {
      return { ok: false, status: "missing", reason: "item or conversation unavailable" };
    }
    throw new Error("Xianyu chat page did not open or could not be verified for item " + INPUT.id);
  }

  try {
    await chat.waitForFunction(() => !!document.querySelector('textarea, [contenteditable="true"], [class*="message-item"], [class*="msg-item"], [class*="bubble"]'), undefined, { timeout: TIMEOUT_MS });
  } catch (error) {
    const state = await pageProbe(chat);
    if (BLOCKED_RE.test(state.text)) {
      return { ok: false, status: "blocked", reason: "login or verification required" };
    }
    if (MISSING_RE.test(state.text)) {
      return { ok: false, status: "missing", reason: "item or conversation unavailable" };
    }
    throw new Error("Xianyu chat rendered neither an input nor a message area within 30s");
  }

  return { ok: true, chat: chat, seller: seller };
}

function conversationIdOf(url, sellerId) {
  const names = ["conversationId", "cid", "chatId"];
  try {
    const parsed = new URL(url);
    for (const name of names) {
      const value = parsed.searchParams.get(name);
      if (value) {
        return value;
      }
    }
    const hash = parsed.hash && parsed.hash.indexOf("?") !== -1
      ? parsed.hash.slice(parsed.hash.indexOf("?"))
      : "";
    if (hash) {
      const params = new URLSearchParams(hash);
      for (const name of names) {
        const value = params.get(name);
        if (value) {
          return value;
        }
      }
    }
  } catch (error) {
    // Fall back to the seller id below.
  }
  return sellerId;
}
`.replace("__CHAT_PAGE_LABEL__", JSON.stringify(input.pageLabel));
}

const READ_BODY = String.raw`
const opened = await openChat();
if (!opened.ok) {
  return { status: opened.status, requestedId: INPUT.id, reason: opened.reason };
}

const chat = opened.chat;
const chatUrl = await chat.url();
const state = await readChat(chat, INPUT.limit);

if (state.blocked) {
  return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
}
if (state.missing) {
  return { status: "missing", requestedId: INPUT.id, reason: "item or conversation unavailable" };
}
if (state.input.count === 0 && state.messages.length === 0) {
  throw new Error("Xianyu chat rendered no input and no messages");
}

return {
  status: "ok",
  requestedId: INPUT.id,
  data: {
    sellerId: opened.seller.sellerId,
    sellerName: opened.seller.sellerName,
    conversationId: conversationIdOf(chatUrl, opened.seller.sellerId),
    url: chatUrl,
    messages: state.messages,
  },
};
`;

const SEND_BODY = String.raw`
const opened = await openChat();
if (!opened.ok) {
  return { status: opened.status, requestedId: INPUT.id, reason: opened.reason };
}

const chat = opened.chat;
const CHAT_INPUT = '[data-xianyu-chat-input="1"]';

const marker = await chat.evaluate(() => {
  const visible = (element) => {
    if (!element || typeof element.getBoundingClientRect !== "function") {
      return false;
    }
    const rect = element.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) {
      return false;
    }
    const style = window.getComputedStyle(element);
    return style.display !== "none" && style.visibility !== "hidden";
  };
  const textareas = [];
  for (const element of document.querySelectorAll("textarea")) {
    if (visible(element) && !element.disabled && !element.readOnly) {
      textareas.push(element);
    }
  }
  const editables = [];
  for (const element of document.querySelectorAll('[contenteditable="true"]')) {
    if (visible(element)) {
      editables.push(element);
    }
  }
  const candidates = textareas.length > 0 ? textareas : editables;
  const kind = textareas.length > 0 ? "textarea" : (editables.length > 0 ? "contenteditable" : "none");
  if (candidates.length === 1) {
    candidates[0].setAttribute("data-xianyu-chat-input", "1");
  }
  return { kind: kind, count: candidates.length };
});

if (marker.count !== 1) {
  throw new Error("Xianyu chat input is not uniquely identifiable: found " + marker.count + " visible " + marker.kind + " control(s)");
}

const baseline = await readChat(chat, 50);
const baselineMessages = Array.isArray(baseline.messages) ? baseline.messages : [];

await chat.fill(CHAT_INPUT, INPUT.text);
const filled = await readInputValue(chat, CHAT_INPUT);
if (flat(filled) !== flat(INPUT.text)) {
  throw new Error("Xianyu chat input did not retain the full message");
}

await chat.evaluate(() => {
  window.__xianyuNetCapture = { entries: [], startedAt: Date.now() };
  if (window.__xianyuNetHooked) {
    return;
  }
  window.__xianyuNetHooked = true;
  const push = (entry) => {
    const current = window.__xianyuNetCapture;
    if (!current || !entry || !entry.url) {
      return;
    }
    current.entries.push(entry);
    if (current.entries.length > 20) {
      current.entries.shift();
    }
  };
  const snippet = (text) => {
    if (typeof text !== "string") {
      return null;
    }
    return text.length > 1000 ? text.slice(0, 1000) : text;
  };
  if (typeof window.fetch === "function") {
    const originalFetch = window.fetch.bind(window);
    window.fetch = function (input, init) {
      const method = String((init && init.method) || (input && input.method) || "GET").toUpperCase();
      const url = typeof input === "string" ? input : (input && input.url ? String(input.url) : "");
      const promise = originalFetch(input, init);
      if (method !== "GET") {
        promise.then((response) => {
          try {
            const clone = response.clone();
            clone.text().then((text) => {
              push({ method: method, url: url, httpStatus: response.status, body: snippet(text), at: Date.now() });
            }).catch(() => {});
          } catch (error) {
            // Some responses cannot be cloned; keep the network hook silent.
          }
        }).catch(() => {});
      }
      return promise;
    };
  }
  if (typeof XMLHttpRequest === "function") {
    const originalOpen = XMLHttpRequest.prototype.open;
    const originalSend = XMLHttpRequest.prototype.send;
    XMLHttpRequest.prototype.open = function (method, url) {
      this.__xianyuRequest = { method: String(method || "GET").toUpperCase(), url: String(url || "") };
      return originalOpen.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function () {
      const meta = this.__xianyuRequest;
      if (meta && meta.method !== "GET") {
        this.addEventListener("loadend", function () {
          let text = null;
          try {
            if (!this.responseType || this.responseType === "text") {
              text = this.responseText;
            }
          } catch (error) {
            text = null;
          }
          push({ method: meta.method, url: meta.url, httpStatus: this.status || null, body: snippet(text), at: Date.now() });
        });
      }
      return originalSend.apply(this, arguments);
    };
  }
});

let receipt = null;
const sendSelectors = ['text="发 送"', 'text="发送"', 'loc=role:button[name="发 送"]'];
let sendError = null;
for (const selector of sendSelectors) {
  try {
    receipt = await chat.click(selector, { timeout: 5000 });
    sendError = null;
    break;
  } catch (error) {
    sendError = error;
  }
}
if (receipt === null) {
  throw new Error("Xianyu chat send button could not be clicked: " + describe(sendError));
}
if (receipt && receipt.dialog) {
  try {
    await chat.dismissDialog();
  } catch (error) {
    // The dialog may already be gone.
  }
  throw new Error("Xianyu chat send triggered an unexpected dialog");
}
if (receipt && Array.isArray(receipt.popups) && receipt.popups.length > 0) {
  throw new Error("Xianyu chat send opened an unexpected page");
}

const messageIdentity = (message) => {
  const id = message && typeof message.messageId === "string" ? message.messageId.trim() : "";
  if (id !== "") {
    return "id:" + id;
  }
  return "fp:" + [message.sender, message.text, message.time || ""].join("\u0000");
};
const appendedSince = (base, after) => {
  if (!Array.isArray(after) || after.length === 0) {
    return [];
  }
  if (!Array.isArray(base) || base.length === 0) {
    return after.slice();
  }
  const remaining = new Map();
  for (const message of base) {
    const key = messageIdentity(message);
    remaining.set(key, (remaining.get(key) || 0) + 1);
  }
  const appended = [];
  let matched = 0;
  for (const message of after) {
    const key = messageIdentity(message);
    const count = remaining.get(key) || 0;
    if (count > 0) {
      remaining.set(key, count - 1);
      matched += 1;
    } else {
      appended.push(message);
    }
  }
  if (matched === 0) {
    return [];
  }
  return appended;
};

let cleared = false;
let appeared = false;
let sentMessage = null;
const sendDeadline = Date.now() + 20000;
while (Date.now() < sendDeadline) {
  const state = await readChat(chat, 50);
  const current = await readInputValue(chat, CHAT_INPUT);
  cleared = flat(current) === "";
  const appended = appendedSince(baselineMessages, state.messages);
  const match = appended.slice().reverse().find((entry) => entry && entry.sender === "me" && flat(entry.text) === flat(INPUT.text));
  if (match) {
    appeared = true;
    sentMessage = match;
  }
  if (cleared && appeared) {
    break;
  }
  await chat.waitForTimeout(300);
}

if (!cleared || !appeared || sentMessage === null) {
  const reason = !cleared && !appeared
    ? "input was not cleared and the sent message was not found in chat"
    : (!cleared ? "input was not cleared after send" : "sent message was not found in chat");
  return {
    status: "unconfirmed",
    requestedId: INPUT.id,
    reason: reason,
    detail: { inputCleared: cleared, messageAppeared: appeared },
  };
}

let netCapture = null;
try {
  netCapture = await chat.evaluate(() => {
    const current = window.__xianyuNetCapture;
    if (!current || !Array.isArray(current.entries)) {
      return null;
    }
    return current.entries.slice(-20);
  });
} catch (error) {
  netCapture = null;
}

let serverAck = null;
if (Array.isArray(netCapture) && netCapture.length > 0) {
  const candidates = netCapture.filter((entry) =>
    entry
    && entry.url
    && entry.method
    && /^(?:POST|PUT|PATCH)$/i.test(String(entry.method))
    && SEND_ACK_URL_RE.test(String(entry.url))
    && typeof entry.httpStatus === "number"
    && entry.httpStatus >= 200
    && entry.httpStatus < 300
  );
  if (candidates.length > 0) {
    const chosen = candidates.slice(-1)[0];
    let messageId = null;
    if (chosen.body) {
      try {
        const parsed = JSON.parse(chosen.body);
        const findId = (value, depth) => {
          if (!value || typeof value !== "object" || depth > 3) {
            return null;
          }
          for (const key of ["messageId", "msgId", "message_id", "msg_id"]) {
            const candidate = value[key];
            if ((typeof candidate === "string" && candidate.trim() !== "") || typeof candidate === "number") {
              return String(candidate);
            }
          }
          for (const key of Object.keys(value)) {
            const nested = findId(value[key], depth + 1);
            if (nested) {
              return nested;
            }
          }
          return null;
        };
        messageId = findId(parsed, 0);
      } catch (error) {
        messageId = null;
      }
    }
    serverAck = {
      method: String(chosen.method).toUpperCase(),
      url: String(chosen.url),
      httpStatus: typeof chosen.httpStatus === "number" ? chosen.httpStatus : null,
      ok: true,
      messageId: messageId,
      responseSnippet: chosen.body || null,
    };
  }
}

const deliveryStatus = sentMessage.status ? sentMessage.status : "sent";
const sentMessageId = sentMessage.messageId ? sentMessage.messageId : null;
const chatUrl = await chat.url();
return {
  status: "ok",
  requestedId: INPUT.id,
  data: {
    sellerId: opened.seller.sellerId,
    sellerName: opened.seller.sellerName,
    conversationId: conversationIdOf(chatUrl, opened.seller.sellerId),
    url: chatUrl,
    sent: true,
    inputCleared: true,
    messageAppeared: true,
    deliveryStatus: deliveryStatus,
    messageId: sentMessageId,
    serverAck: serverAck,
    message: INPUT.text,
  },
};
`;

export function buildChatReadScript(
  id: string,
  limit: number,
  options: ChatScriptOptions = {},
): string {
  const itemId = requireItemId(id);
  const safeLimit = normalizeLimit(limit);
  const pageLabel = normalizePageLabel(options.pageLabel);
  const conversationId = normalizeConversationOption(options.conversationId);
  return `${buildPreamble({ id: itemId, limit: safeLimit, pageLabel, conversationId })}${READ_BODY}`;
}

export function buildChatSendScript(
  id: string,
  text: string,
  options: ChatScriptOptions = {},
): string {
  const itemId = requireItemId(id);
  const message = requireMessage(text);
  const pageLabel = normalizePageLabel(options.pageLabel);
  const conversationId = normalizeConversationOption(options.conversationId);
  return `${buildPreamble({ id: itemId, limit: 5, text: message, pageLabel, conversationId })}${SEND_BODY}`;
}

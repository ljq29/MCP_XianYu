import { mkdir, readFile, rename, writeFile } from "node:fs/promises";
import { dirname } from "node:path";
import type { ChatMessage, ItemChatResult } from "./chat.js";
import { XIANYU_ERROR_CODES, XianyuError } from "./errors.js";
import { extractItemId } from "./search.js";

const INBOX_VERSION = 1;
const MAX_SNAPSHOT_MESSAGES = 50;
const DEFAULT_WAIT_LIMIT = 50;
const MAX_BACKOFF_MS = 300_000;
const DEFAULT_MAX_MESSAGES = 5000;
const FINGERPRINT_ID_SEPARATOR = "\u0000id\u0000";

export interface InboxMessage {
  id: string;
  itemId: string;
  sellerId: string | null;
  sellerName: string | null;
  conversationId: string | null;
  sender: ChatMessage["sender"];
  text: string;
  time: string | null;
  status: string | null;
  messageId: string | null;
  receivedAt: string;
  ackedAt: string | null;
}

export interface WatchedConversation {
  itemId: string;
  sellerId: string | null;
  sellerName: string | null;
  conversationId: string | null;
  watchedAt: string;
  seeded: boolean;
  snapshot: string[];
  seedAfterMeText: string | null;
  lastPolledAt: string | null;
  lastError: string | null;
  failureCount: number;
  nextAttemptAt: string | null;
}

export interface ConversationView {
  itemId: string;
  sellerId: string | null;
  sellerName: string | null;
  conversationId: string | null;
  watchedAt: string;
  seeded: boolean;
  lastPolledAt: string | null;
  lastError: string | null;
  pendingCount: number;
}

interface InboxFileData {
  version: number;
  nextSeq: number;
  conversations: Record<string, WatchedConversation>;
  messages: InboxMessage[];
}

export interface InboxControllerOptions {
  storePath: string;
  readChat: (itemId: string, conversationId?: string | null) => Promise<ItemChatResult>;
  pollIntervalMs?: number;
  maxWatched?: number;
  maxMessages?: number;
  now?: () => Date;
  log?: (message: string) => void;
}

export interface ReadInboxInput {
  idOrUrl?: string;
  limit?: number;
}

export interface ReadInboxResult {
  messages: InboxMessage[];
  pendingCount: number;
}

export interface WaitForMessagesInput extends ReadInboxInput {
  timeoutMs: number;
}

export interface WaitForMessagesResult extends ReadInboxResult {
  status: "messages" | "timeout";
}

export interface AckMessagesInput {
  ids?: string[];
  idOrUrl?: string;
}

export interface AckMessagesResult {
  acked: number;
  ackedIds: string[];
  pendingCount: number;
}

export interface InboxStatus {
  watcher: {
    running: boolean;
    polling: boolean;
    intervalMs: number;
    maxWatched: number;
  };
  conversations: ConversationView[];
  pendingCount: number;
}

function baseFingerprint(message: Pick<ChatMessage, "sender" | "text" | "time">): string {
  return [message.sender, message.text, message.time ?? ""].join("\u0000");
}

export function messageFingerprint(
  message: Pick<ChatMessage, "sender" | "text" | "time" | "messageId">,
): string {
  const base = baseFingerprint(message);
  const id = typeof message.messageId === "string" ? message.messageId.trim() : "";
  return id === "" ? base : `${base}${FINGERPRINT_ID_SEPARATOR}${id}`;
}

function parseSnapshotEntry(entry: string): { base: string; id: string | null } {
  const index = entry.lastIndexOf(FINGERPRINT_ID_SEPARATOR);
  if (index === -1) {
    return { base: entry, id: null };
  }
  return {
    base: entry.slice(0, index),
    id: entry.slice(index + FINGERPRINT_ID_SEPARATOR.length),
  };
}

function looseKeyFromBase(base: string): string {
  const lastSeparator = base.lastIndexOf("\u0000");
  return lastSeparator === -1 ? base : base.slice(0, lastSeparator);
}

export function diffNewMessages(previous: string[], current: ChatMessage[]): ChatMessage[] {
  if (current.length === 0) {
    return [];
  }
  if (previous.length === 0) {
    return current.slice();
  }

  const entries = previous.map((entry) => {
    const parsed = parseSnapshotEntry(entry);
    return { base: parsed.base, id: parsed.id, loose: looseKeyFromBase(parsed.base), used: false };
  });
  const keys = current.map((message) => {
    const base = baseFingerprint(message);
    const rawId = typeof message.messageId === "string" ? message.messageId.trim() : "";
    return {
      base,
      id: rawId === "" ? null : rawId,
      loose: looseKeyFromBase(base),
    };
  });
  const matched = new Array<boolean>(current.length).fill(false);

  for (let index = 0; index < current.length; index += 1) {
    const id = keys[index]!.id;
    if (id === null) {
      continue;
    }
    const previousIndex = entries.findIndex((entry) => !entry.used && entry.id === id);
    if (previousIndex !== -1) {
      entries[previousIndex]!.used = true;
      matched[index] = true;
    }
  }
  for (let index = 0; index < current.length; index += 1) {
    if (matched[index]) {
      continue;
    }
    const base = keys[index]!.base;
    const previousIndex = entries.findIndex((entry) => !entry.used && entry.base === base);
    if (previousIndex !== -1) {
      entries[previousIndex]!.used = true;
      matched[index] = true;
    }
  }
  for (let index = 0; index < current.length; index += 1) {
    if (matched[index]) {
      continue;
    }
    const loose = keys[index]!.loose;
    const previousIndex = entries.findIndex((entry) => !entry.used && entry.loose === loose);
    if (previousIndex !== -1) {
      entries[previousIndex]!.used = true;
      matched[index] = true;
    }
  }
  return current.filter((_, index) => !matched[index]);
}

function emptyInbox(): InboxFileData {
  return { version: INBOX_VERSION, nextSeq: 1, conversations: {}, messages: [] };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function asNullableString(value: unknown): string | null {
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

function validateConversation(itemId: string, raw: unknown): WatchedConversation {
  const record = isRecord(raw) ? raw : {};
  const snapshot = Array.isArray(record.snapshot)
    ? record.snapshot.filter((entry): entry is string => typeof entry === "string")
    : [];
  return {
    itemId,
    sellerId: asNullableString(record.sellerId),
    sellerName: asNullableString(record.sellerName),
    conversationId: asNullableString(record.conversationId),
    watchedAt: typeof record.watchedAt === "string" ? record.watchedAt : new Date(0).toISOString(),
    seeded: record.seeded !== false,
    snapshot,
    seedAfterMeText: asNullableString(record.seedAfterMeText),
    lastPolledAt: asNullableString(record.lastPolledAt),
    lastError: asNullableString(record.lastError),
    failureCount: typeof record.failureCount === "number" && Number.isFinite(record.failureCount)
      ? Math.max(0, Math.trunc(record.failureCount))
      : 0,
    nextAttemptAt: asNullableString(record.nextAttemptAt),
  };
}

function validateMessage(raw: unknown): InboxMessage | null {
  if (!isRecord(raw)) {
    return null;
  }
  if (
    typeof raw.id !== "string" ||
    typeof raw.itemId !== "string" ||
    typeof raw.text !== "string" ||
    typeof raw.receivedAt !== "string"
  ) {
    return null;
  }
  const sender = raw.sender === "me" || raw.sender === "seller" || raw.sender === "unknown" ? raw.sender : "unknown";
  return {
    id: raw.id,
    itemId: raw.itemId,
    sellerId: asNullableString(raw.sellerId),
    sellerName: asNullableString(raw.sellerName),
    conversationId: asNullableString(raw.conversationId),
    sender,
    text: raw.text,
    time: asNullableString(raw.time),
    status: asNullableString(raw.status),
    messageId: asNullableString(raw.messageId),
    receivedAt: raw.receivedAt,
    ackedAt: asNullableString(raw.ackedAt),
  };
}

function validateInboxFile(raw: unknown): InboxFileData {
  if (!isRecord(raw)) {
    throw new Error("inbox store root must be an object");
  }
  if (raw.version !== INBOX_VERSION) {
    throw new Error(`unsupported inbox store version: ${String(raw.version)}`);
  }
  if (!isRecord(raw.conversations) || !Array.isArray(raw.messages)) {
    throw new Error("inbox store is missing conversations or messages");
  }
  const conversations: Record<string, WatchedConversation> = {};
  for (const [itemId, value] of Object.entries(raw.conversations)) {
    conversations[itemId] = validateConversation(itemId, value);
  }
  const messages: InboxMessage[] = [];
  for (const entry of raw.messages) {
    const message = validateMessage(entry);
    if (message !== null) {
      messages.push(message);
    }
  }
  let maxStoredSeq = 0;
  for (const message of messages) {
    const match = /^msg-(\d+)$/.exec(message.id);
    if (match !== null) {
      const seq = Number.parseInt(match[1]!, 10);
      if (Number.isFinite(seq) && seq > maxStoredSeq) {
        maxStoredSeq = seq;
      }
    }
  }
  const storedNextSeq =
    typeof raw.nextSeq === "number" && Number.isInteger(raw.nextSeq) && raw.nextSeq >= 1
      ? raw.nextSeq
      : 1;
  const nextSeq = Math.max(storedNextSeq, maxStoredSeq + 1);
  return { version: INBOX_VERSION, nextSeq, conversations, messages };
}

function resolveItemId(idOrUrl: string | undefined): string | null {
  if (idOrUrl === undefined) {
    return null;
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

function normalizeMessageForCompare(value: string): string {
  return value.replace(/\s+/g, " ").trim();
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function errorCode(error: unknown): string | null {
  if (isRecord(error) && typeof error.code === "string") {
    return error.code;
  }
  return null;
}

function conversationPersistSignature(conversation: WatchedConversation): string {
  return JSON.stringify({
    sellerId: conversation.sellerId,
    sellerName: conversation.sellerName,
    conversationId: conversation.conversationId,
    seeded: conversation.seeded,
    snapshot: conversation.snapshot,
    seedAfterMeText: conversation.seedAfterMeText,
    lastError: conversation.lastError,
    failureCount: conversation.failureCount,
    nextAttemptAt: conversation.nextAttemptAt,
  });
}

export class InboxController {
  private readonly storePath: string;
  private readonly readChat: (itemId: string, conversationId?: string | null) => Promise<ItemChatResult>;
  private readonly pollIntervalMs: number;
  private readonly maxWatched: number;
  private readonly maxMessages: number;
  private readonly now: () => Date;
  private readonly log: (message: string) => void;

  private data: InboxFileData | null = null;
  private loadPromise: Promise<void> | null = null;
  private saveChain: Promise<void> = Promise.resolve();
  private saveCounter = 0;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private started = false;
  private stopped = false;
  private polling = false;
  private waiters = new Set<() => void>();

  constructor(options: InboxControllerOptions) {
    this.storePath = options.storePath;
    this.readChat = options.readChat;
    this.pollIntervalMs = options.pollIntervalMs ?? 30_000;
    this.maxWatched = options.maxWatched ?? 10;
    this.maxMessages =
      options.maxMessages !== undefined && Number.isFinite(options.maxMessages)
        ? Math.max(1, Math.trunc(options.maxMessages))
        : DEFAULT_MAX_MESSAGES;
    this.now = options.now ?? (() => new Date());
    this.log = options.log ?? ((message) => console.error(`[xianyu-inbox] ${message}`));
  }

  start(): void {
    if (this.started && !this.stopped) {
      return;
    }
    this.started = true;
    this.stopped = false;
    this.scheduleTick(0);
  }

  stop(): void {
    this.stopped = true;
    this.started = false;
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.notifyWaiters();
  }

  async watch(idOrUrl: string): Promise<ConversationView> {
    const itemId = resolveItemId(idOrUrl);
    if (itemId === null) {
      throw new XianyuError(XIANYU_ERROR_CODES.invalidItemId, "idOrUrl must be a Xianyu item id or url");
    }
    await this.ensureLoaded();
    const existing = this.data?.conversations[itemId];
    if (existing) {
      return this.viewOf(existing);
    }
    if (Object.keys(this.data?.conversations ?? {}).length >= this.maxWatched) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.watchLimitReached,
        `At most ${this.maxWatched} conversations can be watched at once`,
      );
    }

    const chat = await this.readChat(itemId, null);
    await this.ensureLoaded();
    const raced = this.data?.conversations[itemId];
    if (raced) {
      return this.viewOf(raced);
    }
    if (Object.keys(this.data?.conversations ?? {}).length >= this.maxWatched) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.watchLimitReached,
        `At most ${this.maxWatched} conversations can be watched at once`,
      );
    }
    const snapshotMessages = chat.messages.slice(-MAX_SNAPSHOT_MESSAGES);
    const conversation: WatchedConversation = {
      itemId,
      sellerId: chat.sellerId,
      sellerName: chat.sellerName,
      conversationId: chat.conversationId,
      watchedAt: this.now().toISOString(),
      seeded: true,
      snapshot: snapshotMessages.map(messageFingerprint),
      seedAfterMeText: null,
      lastPolledAt: this.now().toISOString(),
      lastError: null,
      failureCount: 0,
      nextAttemptAt: null,
    };
    if (this.data !== null) {
      this.data.conversations[itemId] = conversation;
      await this.persist();
    }
    return this.viewOf(conversation);
  }

  async ensureWatched(itemId: string, sentText?: string): Promise<ConversationView | null> {
    await this.ensureLoaded();
    const existing = this.data?.conversations[itemId];
    if (existing) {
      return this.viewOf(existing);
    }
    if (Object.keys(this.data?.conversations ?? {}).length >= this.maxWatched) {
      this.log(`watch limit reached, not watching ${itemId}`);
      return null;
    }
    const conversation: WatchedConversation = {
      itemId,
      sellerId: null,
      sellerName: null,
      conversationId: null,
      watchedAt: this.now().toISOString(),
      seeded: false,
      snapshot: [],
      seedAfterMeText: sentText ?? null,
      lastPolledAt: null,
      lastError: null,
      failureCount: 0,
      nextAttemptAt: null,
    };
    if (this.data !== null) {
      this.data.conversations[itemId] = conversation;
      await this.persist();
    }
    this.triggerPollSoon();
    return this.viewOf(conversation);
  }

  async unwatch(idOrUrl: string): Promise<{ itemId: string; removed: boolean }> {
    const itemId = resolveItemId(idOrUrl);
    if (itemId === null) {
      throw new XianyuError(XIANYU_ERROR_CODES.invalidItemId, "idOrUrl must be a Xianyu item id or url");
    }
    await this.ensureLoaded();
    const existed = this.data !== null && itemId in this.data.conversations;
    if (existed && this.data !== null) {
      delete this.data.conversations[itemId];
      await this.persist();
    }
    return { itemId, removed: existed };
  }

  async pollOnce(): Promise<void> {
    if (this.polling) {
      return;
    }
    this.polling = true;
    try {
      await this.ensureLoaded();
      if (this.data === null) {
        return;
      }
      const itemIds = Object.keys(this.data.conversations);
      for (const itemId of itemIds) {
        if (this.stopped) {
          break;
        }
        const conversation = this.data.conversations[itemId];
        if (!conversation) {
          continue;
        }
        const nextAttempt = conversation.nextAttemptAt === null
          ? NaN
          : Date.parse(conversation.nextAttemptAt);
        if (Number.isFinite(nextAttempt) && nextAttempt > this.now().getTime()) {
          continue;
        }
        await this.pollConversation(conversation);
      }
    } finally {
      this.polling = false;
    }
  }

  async readInbox(input: ReadInboxInput = {}): Promise<ReadInboxResult> {
    const itemId = resolveItemId(input.idOrUrl);
    const limit = normalizePendingLimit(input.limit);
    await this.ensureLoaded();
    return this.pending(itemId, limit);
  }

  async waitForMessages(input: WaitForMessagesInput): Promise<WaitForMessagesResult> {
    const itemId = resolveItemId(input.idOrUrl);
    const limit = normalizePendingLimit(input.limit);
    const deadline = Date.now() + Math.max(0, input.timeoutMs);
    for (;;) {
      await this.ensureLoaded();
      const pending = this.pending(itemId, limit);
      if (pending.messages.length > 0) {
        return { status: "messages", ...pending };
      }
      if (this.stopped) {
        return { status: "timeout", ...pending };
      }
      const remaining = deadline - Date.now();
      if (remaining <= 0) {
        return { status: "timeout", ...pending };
      }
      await new Promise<void>((resolve) => {
        const wake = (): void => {
          clearTimeout(timer);
          this.waiters.delete(wake);
          resolve();
        };
        const timer = setTimeout(wake, remaining);
        this.waiters.add(wake);
      });
    }
  }

  async ackMessages(input: AckMessagesInput): Promise<AckMessagesResult> {
    const ids = Array.isArray(input.ids)
      ? [...new Set(input.ids.map((id) => id.trim()).filter((id) => id !== ""))]
      : [];
    const itemId = resolveItemId(input.idOrUrl);
    if (ids.length === 0 && itemId === null) {
      throw new XianyuError(
        XIANYU_ERROR_CODES.invalidAck,
        "ack requires message ids or an idOrUrl conversation selector",
      );
    }
    await this.ensureLoaded();
    if (this.data === null) {
      return { acked: 0, ackedIds: [], pendingCount: 0 };
    }
    const ackedAt = this.now().toISOString();
    const ackedIds: string[] = [];
    for (const message of this.data.messages) {
      if (message.ackedAt !== null) {
        continue;
      }
      const byId = ids.includes(message.id);
      const byConversation = itemId !== null && message.itemId === itemId;
      if (byId || byConversation) {
        message.ackedAt = ackedAt;
        ackedIds.push(message.id);
      }
    }
    if (ackedIds.length > 0) {
      this.pruneMessages();
      await this.persist();
      this.notifyWaiters();
    }
    return {
      acked: ackedIds.length,
      ackedIds,
      pendingCount: this.pending(null, Number.MAX_SAFE_INTEGER).pendingCount,
    };
  }

  async status(): Promise<InboxStatus> {
    await this.ensureLoaded();
    const conversations = Object.values(this.data?.conversations ?? {}).map((conversation) => {
      const view = this.viewOf(conversation);
      return view;
    });
    return {
      watcher: {
        running: this.started && !this.stopped,
        polling: this.polling,
        intervalMs: this.pollIntervalMs,
        maxWatched: this.maxWatched,
      },
      conversations,
      pendingCount: this.pending(null, Number.MAX_SAFE_INTEGER).pendingCount,
    };
  }

  private async ensureLoaded(): Promise<void> {
    if (this.data !== null) {
      return;
    }
    this.loadPromise ??= this.load();
    await this.loadPromise;
  }

  private async load(): Promise<void> {
    try {
      const text = await readFile(this.storePath, "utf8");
      this.data = validateInboxFile(JSON.parse(text) as unknown);
      this.pruneMessages();
    } catch (error) {
      if (isRecord(error) && error.code === "ENOENT") {
        this.data = emptyInbox();
        return;
      }
      throw new Error(`Failed to load Xianyu inbox store at ${this.storePath}: ${errorMessage(error)}`, {
        cause: error,
      });
    }
  }

  private persist(): Promise<void> {
    const snapshot = JSON.stringify(this.data, null, 2);
    this.saveChain = this.saveChain.catch(() => undefined).then(async () => {
      await mkdir(dirname(this.storePath), { recursive: true });
      this.saveCounter += 1;
      const tmpPath = `${this.storePath}.${process.pid}.${this.saveCounter}.tmp`;
      await writeFile(tmpPath, snapshot, "utf8");
      await rename(tmpPath, this.storePath);
    });
    return this.saveChain;
  }

  private scheduleTick(delayMs: number): void {
    if (!this.started || this.stopped || this.timer !== null) {
      return;
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.tick();
    }, delayMs);
    if (typeof this.timer.unref === "function") {
      this.timer.unref();
    }
  }

  private triggerPollSoon(): void {
    if (!this.started || this.stopped) {
      return;
    }
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.scheduleTick(0);
  }

  private async tick(): Promise<void> {
    if (!this.started || this.stopped) {
      return;
    }
    const startedAt = Date.now();
    try {
      await this.pollOnce();
    } catch (error) {
      this.log(`poll failed: ${errorMessage(error)}`);
    }
    if (this.started && !this.stopped) {
      const elapsed = Date.now() - startedAt;
      this.scheduleTick(Math.max(0, this.pollIntervalMs - elapsed));
    }
  }

  private async pollConversation(conversation: WatchedConversation): Promise<void> {
    const signatureBefore = conversationPersistSignature(conversation);
    try {
      const chat = await this.readChat(conversation.itemId, conversation.conversationId);
      const current = chat.messages.slice(-MAX_SNAPSHOT_MESSAGES);
      let incoming: ChatMessage[] = [];

      if (!conversation.seeded) {
        if (conversation.seedAfterMeText !== null && conversation.seedAfterMeText !== "") {
          const target = normalizeMessageForCompare(conversation.seedAfterMeText);
          let lastMeIndex = -1;
          for (let index = current.length - 1; index >= 0; index -= 1) {
            const message = current[index];
            if (
              message !== undefined &&
              message.sender === "me" &&
              normalizeMessageForCompare(message.text) === target
            ) {
              lastMeIndex = index;
              break;
            }
          }
          if (lastMeIndex !== -1) {
            incoming = current.slice(lastMeIndex + 1).filter((message) => message.sender === "seller");
          }
        }
        conversation.seeded = true;
        conversation.seedAfterMeText = null;
        conversation.snapshot = current.map(messageFingerprint);
      } else {
        const appended = diffNewMessages(conversation.snapshot, current);
        incoming = appended.filter((message) => message.sender === "seller");
        conversation.snapshot = current.map(messageFingerprint);
      }

      conversation.sellerId = chat.sellerId ?? conversation.sellerId;
      conversation.sellerName = chat.sellerName ?? conversation.sellerName;
      conversation.conversationId = chat.conversationId ?? conversation.conversationId;
      conversation.lastPolledAt = this.now().toISOString();
      conversation.lastError = null;
      conversation.failureCount = 0;
      conversation.nextAttemptAt = null;

      let messagesChanged = false;
      if (incoming.length > 0 && this.data !== null) {
        const receivedAt = this.now().toISOString();
        for (const message of incoming) {
          const seq = this.data.nextSeq;
          this.data.nextSeq += 1;
          this.data.messages.push({
            id: `msg-${seq}`,
            itemId: conversation.itemId,
            sellerId: conversation.sellerId,
            sellerName: conversation.sellerName,
            conversationId: conversation.conversationId,
            sender: message.sender,
            text: message.text,
            time: message.time,
            status: message.status ?? null,
            messageId: message.messageId ?? null,
            receivedAt,
            ackedAt: null,
          });
        }
        messagesChanged = true;
      }
      if (this.pruneMessages()) {
        messagesChanged = true;
      }
      const shouldPersist =
        messagesChanged || conversationPersistSignature(conversation) !== signatureBefore;
      if (shouldPersist) {
        await this.persist();
      }
      if (incoming.length > 0) {
        this.notifyWaiters();
      }
    } catch (error) {
      conversation.failureCount += 1;
      conversation.lastError = errorMessage(error);
      const blocked = errorCode(error) === XIANYU_ERROR_CODES.blocked;
      const baseDelay = blocked ? Math.max(this.pollIntervalMs, 60_000) : this.pollIntervalMs;
      const delay = Math.min(MAX_BACKOFF_MS, baseDelay * Math.pow(2, Math.min(conversation.failureCount - 1, 5)));
      conversation.nextAttemptAt = new Date(this.now().getTime() + delay).toISOString();
      if (conversationPersistSignature(conversation) !== signatureBefore) {
        await this.persist();
      }
    }
  }

  private pruneMessages(): boolean {
    if (this.data === null) {
      return false;
    }
    let removed = false;
    let index = 0;
    while (index < this.data.messages.length && this.data.messages.length > this.maxMessages) {
      if (this.data.messages[index]!.ackedAt !== null) {
        this.data.messages.splice(index, 1);
        removed = true;
      } else {
        index += 1;
      }
    }
    return removed;
  }

  private pending(itemId: string | null, limit: number): ReadInboxResult {
    if (this.data === null) {
      return { messages: [], pendingCount: 0 };
    }
    const matching = this.data.messages.filter(
      (message) => message.ackedAt === null && (itemId === null || message.itemId === itemId),
    );
    return {
      messages: matching.slice(0, limit).map((message) => ({ ...message })),
      pendingCount: matching.length,
    };
  }

  private viewOf(conversation: WatchedConversation): ConversationView {
    const pendingCount = this.data === null
      ? 0
      : this.data.messages.filter(
        (message) => message.ackedAt === null && message.itemId === conversation.itemId,
      ).length;
    return {
      itemId: conversation.itemId,
      sellerId: conversation.sellerId,
      sellerName: conversation.sellerName,
      conversationId: conversation.conversationId,
      watchedAt: conversation.watchedAt,
      seeded: conversation.seeded,
      lastPolledAt: conversation.lastPolledAt,
      lastError: conversation.lastError,
      pendingCount,
    };
  }

  private notifyWaiters(): void {
    for (const waiter of [...this.waiters]) {
      waiter();
    }
  }
}

function normalizePendingLimit(limit: number | undefined): number {
  if (limit === undefined || !Number.isFinite(limit)) {
    return DEFAULT_WAIT_LIMIT;
  }
  const value = Math.trunc(limit);
  return Math.min(Math.max(value, 1), 200);
}

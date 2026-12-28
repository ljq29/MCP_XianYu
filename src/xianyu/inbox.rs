use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use futures::future::BoxFuture;
use serde::ser::{SerializeMap, SerializeStruct};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use tokio::sync::{Mutex, Notify};
use tokio::task::JoinHandle;

use crate::error::{codes, XResult, XianyuError};
use crate::time::{format_iso, parse_iso_millis};
use crate::xianyu::chat::{ChatMessage, ItemChatResult};
use crate::xianyu::search::extract_item_id;

const INBOX_VERSION: i64 = 1;
const MAX_SNAPSHOT_MESSAGES: usize = 50;
const DEFAULT_WAIT_LIMIT: usize = 50;
const MAX_BACKOFF_MS: u64 = 300_000;
const BLOCKED_BACKOFF_BASE_MS: u64 = 60_000;
const DEFAULT_MAX_MESSAGES: usize = 5000;
const FINGERPRINT_ID_SEPARATOR: &str = "\u{0000}id\u{0000}";
const EPOCH_ISO: &str = "1970-01-01T00:00:00.000Z";

pub type ReadChatFn = Arc<
    dyn Fn(String, Option<String>) -> BoxFuture<'static, XResult<ItemChatResult>> + Send + Sync,
>;

#[derive(Clone)]
pub struct InboxOptions {
    pub store_path: PathBuf,
    pub read_chat: ReadChatFn,
    pub poll_interval_ms: u64,
    pub max_watched: usize,
    pub max_messages: usize,
    pub now: Option<Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>>,
    pub in_memory: bool,
}

impl InboxOptions {
    pub fn new(store_path: impl Into<PathBuf>, read_chat: ReadChatFn) -> Self {
        Self {
            store_path: store_path.into(),
            read_chat,
            poll_interval_ms: 30_000,
            max_watched: 10,
            max_messages: DEFAULT_MAX_MESSAGES,
            now: None,
            in_memory: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxMessage {
    pub id: String,
    pub item_id: String,
    pub seller_id: Option<String>,
    pub seller_name: Option<String>,
    pub conversation_id: Option<String>,
    pub sender: String,
    pub text: String,
    pub time: Option<String>,
    pub status: Option<String>,
    pub message_id: Option<String>,
    pub received_at: String,
    pub acked_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchedConversation {
    pub item_id: String,
    pub seller_id: Option<String>,
    pub seller_name: Option<String>,
    pub conversation_id: Option<String>,
    pub watched_at: String,
    pub seeded: bool,
    pub snapshot: Vec<String>,
    pub seed_after_me_text: Option<String>,
    pub last_polled_at: Option<String>,
    pub last_error: Option<String>,
    pub failure_count: i64,
    pub next_attempt_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationView {
    pub item_id: String,
    pub seller_id: Option<String>,
    pub seller_name: Option<String>,
    pub conversation_id: Option<String>,
    pub watched_at: String,
    pub seeded: bool,
    pub last_polled_at: Option<String>,
    pub last_error: Option<String>,
    pub pending_count: usize,
}

#[derive(Debug, Clone)]
struct InboxFileData {
    version: i64,
    next_seq: i64,
    conversations: Vec<(String, WatchedConversation)>,
    messages: Vec<InboxMessage>,
}

impl InboxFileData {
    fn conversation(&self, item_id: &str) -> Option<&WatchedConversation> {
        self.conversations
            .iter()
            .find(|(key, _)| key == item_id)
            .map(|(_, conversation)| conversation)
    }

    fn has_conversation(&self, item_id: &str) -> bool {
        self.conversation(item_id).is_some()
    }

    fn upsert_conversation(&mut self, item_id: &str, conversation: WatchedConversation) {
        if let Some((_, existing)) = self
            .conversations
            .iter_mut()
            .find(|(key, _)| key == item_id)
        {
            *existing = conversation;
        } else {
            self.conversations.push((item_id.to_string(), conversation));
        }
    }

    fn remove_conversation(&mut self, item_id: &str) -> Option<WatchedConversation> {
        let index = self
            .conversations
            .iter()
            .position(|(key, _)| key == item_id)?;
        Some(self.conversations.remove(index).1)
    }
}

impl Serialize for InboxFileData {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        struct Conversations<'a>(&'a [(String, WatchedConversation)]);

        impl Serialize for Conversations<'_> {
            fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
            where
                S: Serializer,
            {
                let mut map = serializer.serialize_map(Some(self.0.len()))?;
                for (key, value) in self.0 {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }

        let mut state = serializer.serialize_struct("InboxFileData", 4)?;
        state.serialize_field("version", &self.version)?;
        state.serialize_field("nextSeq", &self.next_seq)?;
        state.serialize_field("conversations", &Conversations(&self.conversations))?;
        state.serialize_field("messages", &self.messages)?;
        state.end()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReadInboxInput {
    pub id_or_url: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct WaitForMessagesInput {
    pub id_or_url: Option<String>,
    pub limit: Option<usize>,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AckMessagesInput {
    pub ids: Option<Vec<String>>,
    pub id_or_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadInboxResult {
    pub messages: Vec<InboxMessage>,
    pub pending_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitForMessagesResult {
    pub status: String,
    pub messages: Vec<InboxMessage>,
    pub pending_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AckMessagesResult {
    pub acked: usize,
    pub acked_ids: Vec<String>,
    pub pending_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnwatchResult {
    pub item_id: String,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxWatcherStatus {
    pub running: bool,
    pub polling: bool,
    pub interval_ms: u64,
    pub max_watched: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxStatus {
    pub watcher: InboxWatcherStatus,
    pub conversations: Vec<ConversationView>,
    pub pending_count: usize,
}

fn base_fingerprint(message: &ChatMessage) -> String {
    format!(
        "{}\u{0000}{}\u{0000}{}",
        message.sender,
        message.text,
        message.time.as_deref().unwrap_or("")
    )
}

pub fn message_fingerprint(message: &ChatMessage) -> String {
    let base = base_fingerprint(message);
    let id = message.message_id.as_deref().map(str::trim).unwrap_or("");
    if id.is_empty() {
        base
    } else {
        format!("{base}{FINGERPRINT_ID_SEPARATOR}{id}")
    }
}

fn parse_snapshot_entry(entry: &str) -> (String, Option<String>) {
    match entry.rfind(FINGERPRINT_ID_SEPARATOR) {
        None => (entry.to_string(), None),
        Some(index) => (
            entry[..index].to_string(),
            Some(entry[index + FINGERPRINT_ID_SEPARATOR.len()..].to_string()),
        ),
    }
}

fn loose_key_from_base(base: &str) -> &str {
    match base.rfind('\u{0000}') {
        None => base,
        Some(index) => &base[..index],
    }
}

struct SnapshotEntry {
    base: String,
    id: Option<String>,
    loose: String,
    used: bool,
}

struct CurrentKey {
    base: String,
    id: Option<String>,
    loose: String,
}

pub fn diff_new_messages(previous: &[String], current: &[ChatMessage]) -> Vec<ChatMessage> {
    if current.is_empty() {
        return Vec::new();
    }
    if previous.is_empty() {
        return current.to_vec();
    }

    let mut entries: Vec<SnapshotEntry> = previous
        .iter()
        .map(|entry| {
            let (base, id) = parse_snapshot_entry(entry);
            let loose = loose_key_from_base(&base).to_string();
            SnapshotEntry {
                base,
                id,
                loose,
                used: false,
            }
        })
        .collect();
    let keys: Vec<CurrentKey> = current
        .iter()
        .map(|message| {
            let base = base_fingerprint(message);
            let raw_id = message.message_id.as_deref().map(str::trim).unwrap_or("");
            let id = if raw_id.is_empty() {
                None
            } else {
                Some(raw_id.to_string())
            };
            let loose = loose_key_from_base(&base).to_string();
            CurrentKey { base, id, loose }
        })
        .collect();
    let mut matched = vec![false; current.len()];

    for index in 0..current.len() {
        let Some(id) = keys[index].id.as_deref() else {
            continue;
        };
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| !entry.used && entry.id.as_deref() == Some(id))
        {
            entry.used = true;
            matched[index] = true;
        }
    }
    for index in 0..current.len() {
        if matched[index] {
            continue;
        }
        let base = keys[index].base.as_str();
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| !entry.used && entry.base == base)
        {
            entry.used = true;
            matched[index] = true;
        }
    }
    for index in 0..current.len() {
        if matched[index] {
            continue;
        }
        let loose = keys[index].loose.as_str();
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| !entry.used && entry.loose == loose)
        {
            entry.used = true;
            matched[index] = true;
        }
    }

    current
        .iter()
        .enumerate()
        .filter(|(index, _)| !matched[*index])
        .map(|(_, message)| message.clone())
        .collect()
}

fn empty_inbox() -> InboxFileData {
    InboxFileData {
        version: INBOX_VERSION,
        next_seq: 1,
        conversations: Vec::new(),
        messages: Vec::new(),
    }
}

fn as_nullable_string(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    }
}

fn validate_conversation(item_id: &str, raw: &Value) -> WatchedConversation {
    let empty = serde_json::Map::new();
    let record = raw.as_object().unwrap_or(&empty);
    let snapshot = match record.get("snapshot") {
        Some(Value::Array(entries)) => entries
            .iter()
            .filter_map(|entry| entry.as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    };
    let watched_at = match record.get("watchedAt") {
        Some(Value::String(value)) => value.clone(),
        _ => EPOCH_ISO.to_string(),
    };
    let seeded = !matches!(record.get("seeded"), Some(Value::Bool(false)));
    let failure_count = match record.get("failureCount") {
        Some(Value::Number(number)) => number
            .as_f64()
            .filter(|value| value.is_finite())
            .map(|value| value.trunc().max(0.0) as i64)
            .unwrap_or(0),
        _ => 0,
    };
    WatchedConversation {
        item_id: item_id.to_string(),
        seller_id: as_nullable_string(record.get("sellerId")),
        seller_name: as_nullable_string(record.get("sellerName")),
        conversation_id: as_nullable_string(record.get("conversationId")),
        watched_at,
        seeded,
        snapshot,
        seed_after_me_text: as_nullable_string(record.get("seedAfterMeText")),
        last_polled_at: as_nullable_string(record.get("lastPolledAt")),
        last_error: as_nullable_string(record.get("lastError")),
        failure_count,
        next_attempt_at: as_nullable_string(record.get("nextAttemptAt")),
    }
}

fn validate_message(raw: &Value) -> Option<InboxMessage> {
    let record = raw.as_object()?;
    let id = record.get("id")?.as_str()?.to_string();
    let item_id = record.get("itemId")?.as_str()?.to_string();
    let text = record.get("text")?.as_str()?.to_string();
    let received_at = record.get("receivedAt")?.as_str()?.to_string();
    let sender = match record.get("sender").and_then(Value::as_str) {
        Some("me") => "me",
        Some("seller") => "seller",
        Some("unknown") => "unknown",
        _ => "unknown",
    };
    Some(InboxMessage {
        id,
        item_id,
        seller_id: as_nullable_string(record.get("sellerId")),
        seller_name: as_nullable_string(record.get("sellerName")),
        conversation_id: as_nullable_string(record.get("conversationId")),
        sender: sender.to_string(),
        text,
        time: as_nullable_string(record.get("time")),
        status: as_nullable_string(record.get("status")),
        message_id: as_nullable_string(record.get("messageId")),
        received_at,
        acked_at: as_nullable_string(record.get("ackedAt")),
    })
}

fn parse_message_seq(id: &str) -> Option<i64> {
    let rest = id.strip_prefix("msg-")?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    rest.parse::<i64>().ok()
}

fn js_string_value(value: Option<&Value>) -> String {
    match value {
        None => "undefined".to_string(),
        Some(Value::Null) => "null".to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => {
            if let Some(int) = number.as_i64() {
                int.to_string()
            } else if let Some(uint) = number.as_u64() {
                uint.to_string()
            } else if let Some(float) = number.as_f64() {
                if float.fract() == 0.0 && float.abs() < 1e21 {
                    format!("{}", float as i64)
                } else {
                    float.to_string()
                }
            } else {
                number.to_string()
            }
        }
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_string_value(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".to_string(),
    }
}

fn validate_inbox_file(raw: &Value) -> Result<InboxFileData, String> {
    let record = raw
        .as_object()
        .ok_or_else(|| "inbox store root must be an object".to_string())?;
    let version_ok = matches!(
        record.get("version"),
        Some(Value::Number(number)) if number.as_f64() == Some(INBOX_VERSION as f64)
    );
    if !version_ok {
        return Err(format!(
            "unsupported inbox store version: {}",
            js_string_value(record.get("version"))
        ));
    }
    let Some(conversations_raw) = record.get("conversations").and_then(Value::as_object) else {
        return Err("inbox store is missing conversations or messages".to_string());
    };
    let Some(messages_raw) = record.get("messages").and_then(Value::as_array) else {
        return Err("inbox store is missing conversations or messages".to_string());
    };
    let mut conversations: Vec<(String, WatchedConversation)> = Vec::new();
    for (item_id, value) in conversations_raw {
        conversations.push((item_id.clone(), validate_conversation(item_id, value)));
    }
    let messages: Vec<InboxMessage> = messages_raw.iter().filter_map(validate_message).collect();
    let mut max_stored_seq: i64 = 0;
    for message in &messages {
        if let Some(seq) = parse_message_seq(&message.id) {
            if seq > max_stored_seq {
                max_stored_seq = seq;
            }
        }
    }
    let stored_next_seq = match record.get("nextSeq") {
        Some(Value::Number(number)) => match number.as_f64() {
            Some(value) if value.is_finite() && value.fract() == 0.0 && value >= 1.0 => {
                value.trunc() as i64
            }
            _ => 1,
        },
        _ => 1,
    };
    let next_seq = stored_next_seq.max(max_stored_seq.saturating_add(1));
    Ok(InboxFileData {
        version: INBOX_VERSION,
        next_seq,
        conversations,
        messages,
    })
}

fn resolve_item_id(id_or_url: Option<&str>) -> XResult<Option<String>> {
    let Some(value) = id_or_url else {
        return Ok(None);
    };
    match extract_item_id(value) {
        Some(id) => Ok(Some(id)),
        None => Err(XianyuError::new(
            codes::INVALID_ITEM_ID,
            format!("idOrUrl is not a Xianyu item id or url: {value}"),
        )),
    }
}

fn require_item_id(id_or_url: &str) -> XResult<String> {
    resolve_item_id(Some(id_or_url))?.ok_or_else(|| {
        XianyuError::new(
            codes::INVALID_ITEM_ID,
            "idOrUrl must be a Xianyu item id or url",
        )
    })
}

fn normalize_message_for_compare(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn normalize_pending_limit(limit: Option<usize>) -> usize {
    match limit {
        None => DEFAULT_WAIT_LIMIT,
        Some(value) => value.clamp(1, 200),
    }
}

fn conversation_persist_signature(conversation: &WatchedConversation) -> String {
    #[derive(Serialize)]
    struct Signature<'a> {
        #[serde(rename = "sellerId")]
        seller_id: &'a Option<String>,
        #[serde(rename = "sellerName")]
        seller_name: &'a Option<String>,
        #[serde(rename = "conversationId")]
        conversation_id: &'a Option<String>,
        seeded: bool,
        snapshot: &'a Vec<String>,
        #[serde(rename = "seedAfterMeText")]
        seed_after_me_text: &'a Option<String>,
        #[serde(rename = "lastError")]
        last_error: &'a Option<String>,
        #[serde(rename = "failureCount")]
        failure_count: i64,
        #[serde(rename = "nextAttemptAt")]
        next_attempt_at: &'a Option<String>,
    }
    let signature = Signature {
        seller_id: &conversation.seller_id,
        seller_name: &conversation.seller_name,
        conversation_id: &conversation.conversation_id,
        seeded: conversation.seeded,
        snapshot: &conversation.snapshot,
        seed_after_me_text: &conversation.seed_after_me_text,
        last_error: &conversation.last_error,
        failure_count: conversation.failure_count,
        next_attempt_at: &conversation.next_attempt_at,
    };
    serde_json::to_string(&signature).unwrap_or_default()
}

fn last_messages(messages: &[ChatMessage], max: usize) -> &[ChatMessage] {
    let start = messages.len().saturating_sub(max);
    &messages[start..]
}

fn prune_messages(messages: &mut Vec<InboxMessage>, max_messages: usize) -> bool {
    let max_messages = max_messages.max(1);
    let mut removed = false;
    let mut index = 0;
    while index < messages.len() && messages.len() > max_messages {
        if messages[index].acked_at.is_some() {
            messages.remove(index);
            removed = true;
        } else {
            index += 1;
        }
    }
    removed
}

fn pending_from(
    data: Option<&InboxFileData>,
    item_id: Option<&str>,
    limit: usize,
) -> ReadInboxResult {
    let Some(data) = data else {
        return ReadInboxResult {
            messages: Vec::new(),
            pending_count: 0,
        };
    };
    let mut messages = Vec::new();
    let mut pending_count = 0;
    for message in &data.messages {
        if message.acked_at.is_some() {
            continue;
        }
        if let Some(selected) = item_id {
            if message.item_id != selected {
                continue;
            }
        }
        pending_count += 1;
        if messages.len() < limit {
            messages.push(message.clone());
        }
    }
    ReadInboxResult {
        messages,
        pending_count,
    }
}

fn watch_limit_error(max_watched: usize) -> XianyuError {
    XianyuError::new(
        codes::WATCH_LIMIT_REACHED,
        format!("At most {max_watched} conversations can be watched at once"),
    )
}

struct ControllerState {
    data: Option<InboxFileData>,
    load_error: Option<String>,
}

struct PollingGuard<'a> {
    flag: &'a AtomicBool,
}

impl Drop for PollingGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
    }
}

pub struct InboxController {
    store_path: PathBuf,
    read_chat: ReadChatFn,
    poll_interval_ms: u64,
    max_watched: usize,
    max_messages: usize,
    now: Option<Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>>,
    in_memory: bool,
    state: Mutex<ControllerState>,
    load_lock: Mutex<()>,
    save_lock: Mutex<()>,
    save_counter: AtomicU64,
    started: AtomicBool,
    stopped: AtomicBool,
    polling: AtomicBool,
    poll_soon: AtomicBool,
    generation: AtomicU64,
    scheduler_handle: Mutex<Option<JoinHandle<()>>>,
    scheduler_wake: Notify,
    message_notify: Notify,
}

impl InboxController {
    pub fn new(options: InboxOptions) -> Arc<Self> {
        Arc::new(Self {
            store_path: options.store_path,
            read_chat: options.read_chat,
            poll_interval_ms: options.poll_interval_ms,
            max_watched: options.max_watched,
            max_messages: options.max_messages.max(1),
            now: options.now,
            in_memory: options.in_memory,
            state: Mutex::new(ControllerState {
                data: None,
                load_error: None,
            }),
            load_lock: Mutex::new(()),
            save_lock: Mutex::new(()),
            save_counter: AtomicU64::new(0),
            started: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            polling: AtomicBool::new(false),
            poll_soon: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            scheduler_handle: Mutex::new(None),
            scheduler_wake: Notify::new(),
            message_notify: Notify::new(),
        })
    }

    pub async fn start(self: &Arc<Self>) {
        let mut slot = self.scheduler_handle.lock().await;
        if self.started.load(Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst) {
            return;
        }
        self.started.store(true, Ordering::SeqCst);
        self.stopped.store(false, Ordering::SeqCst);
        self.poll_soon.store(false, Ordering::SeqCst);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let controller = Arc::clone(self);
        *slot = Some(tokio::spawn(async move {
            controller.scheduler_loop(generation).await;
        }));
        self.scheduler_wake.notify_waiters();
    }

    pub async fn stop(&self) {
        {
            let mut slot = self.scheduler_handle.lock().await;
            self.stopped.store(true, Ordering::SeqCst);
            self.started.store(false, Ordering::SeqCst);
            self.poll_soon.store(false, Ordering::SeqCst);
            self.generation.fetch_add(1, Ordering::SeqCst);
            *slot = None;
        }
        self.scheduler_wake.notify_waiters();
        self.notify_waiters();
    }

    pub async fn watch(&self, id_or_url: &str) -> XResult<ConversationView> {
        let item_id = require_item_id(id_or_url)?;
        self.ensure_loaded().await?;
        if let Some(existing) = self.get_conversation(&item_id).await {
            return Ok(self.view_for(&existing).await);
        }
        if self.conversation_count().await >= self.max_watched {
            return Err(watch_limit_error(self.max_watched));
        }

        let chat = (self.read_chat)(item_id.clone(), None).await?;
        self.ensure_loaded().await?;
        if let Some(raced) = self.get_conversation(&item_id).await {
            return Ok(self.view_for(&raced).await);
        }
        if self.conversation_count().await >= self.max_watched {
            return Err(watch_limit_error(self.max_watched));
        }
        let snapshot_messages = last_messages(&chat.messages, MAX_SNAPSHOT_MESSAGES);
        let conversation = WatchedConversation {
            item_id: item_id.clone(),
            seller_id: chat.seller_id.clone(),
            seller_name: chat.seller_name.clone(),
            conversation_id: chat.conversation_id.clone(),
            watched_at: self.now_iso(),
            seeded: true,
            snapshot: snapshot_messages.iter().map(message_fingerprint).collect(),
            seed_after_me_text: None,
            last_polled_at: Some(self.now_iso()),
            last_error: None,
            failure_count: 0,
            next_attempt_at: None,
        };
        {
            let mut state = self.state.lock().await;
            if let Some(data) = state.data.as_mut() {
                data.upsert_conversation(&item_id, conversation.clone());
            }
        }
        self.persist().await?;
        Ok(self.view_for(&conversation).await)
    }

    pub async fn ensure_watched(
        &self,
        item_id: &str,
        sent_text: Option<&str>,
    ) -> XResult<Option<ConversationView>> {
        self.ensure_loaded().await?;
        if let Some(existing) = self.get_conversation(item_id).await {
            return Ok(Some(self.view_for(&existing).await));
        }
        if self.conversation_count().await >= self.max_watched {
            eprintln!("[xianyu-inbox] watch limit reached, not watching {item_id}");
            return Ok(None);
        }
        let conversation = WatchedConversation {
            item_id: item_id.to_string(),
            seller_id: None,
            seller_name: None,
            conversation_id: None,
            watched_at: self.now_iso(),
            seeded: false,
            snapshot: Vec::new(),
            seed_after_me_text: sent_text.map(str::to_string),
            last_polled_at: None,
            last_error: None,
            failure_count: 0,
            next_attempt_at: None,
        };
        {
            let mut state = self.state.lock().await;
            if let Some(data) = state.data.as_mut() {
                data.upsert_conversation(item_id, conversation.clone());
            }
        }
        self.persist().await?;
        self.trigger_poll_soon();
        Ok(Some(self.view_for(&conversation).await))
    }

    pub async fn unwatch(&self, id_or_url: &str) -> XResult<UnwatchResult> {
        let item_id = require_item_id(id_or_url)?;
        self.ensure_loaded().await?;
        let existed = {
            let mut state = self.state.lock().await;
            state
                .data
                .as_mut()
                .and_then(|data| data.remove_conversation(&item_id))
                .is_some()
        };
        if existed {
            self.persist().await?;
        }
        Ok(UnwatchResult {
            item_id,
            removed: existed,
        })
    }

    pub async fn poll_once(&self) -> XResult<()> {
        if self.polling.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let _guard = PollingGuard {
            flag: &self.polling,
        };
        self.ensure_loaded().await?;
        let item_ids: Vec<String> = {
            let state = self.state.lock().await;
            match &state.data {
                Some(data) => data
                    .conversations
                    .iter()
                    .map(|(key, _)| key.clone())
                    .collect(),
                None => return Ok(()),
            }
        };
        for item_id in item_ids {
            if self.stopped.load(Ordering::SeqCst) {
                break;
            }
            let conversation = {
                let state = self.state.lock().await;
                state
                    .data
                    .as_ref()
                    .and_then(|data| data.conversation(&item_id).cloned())
            };
            let Some(conversation) = conversation else {
                continue;
            };
            if let Some(next_attempt) = conversation.next_attempt_at.as_deref() {
                if let Some(next_attempt_ms) = parse_iso_millis(next_attempt) {
                    if next_attempt_ms > self.now_utc().timestamp_millis() {
                        continue;
                    }
                }
            }
            self.poll_conversation(conversation).await?;
        }
        Ok(())
    }

    pub async fn read_inbox(&self, input: ReadInboxInput) -> XResult<ReadInboxResult> {
        let item_id = resolve_item_id(input.id_or_url.as_deref())?;
        let limit = normalize_pending_limit(input.limit);
        self.ensure_loaded().await?;
        Ok(self.pending(item_id.as_deref(), limit).await)
    }

    pub async fn wait_for_messages(
        &self,
        input: WaitForMessagesInput,
    ) -> XResult<WaitForMessagesResult> {
        let item_id = resolve_item_id(input.id_or_url.as_deref())?;
        let limit = normalize_pending_limit(input.limit);
        let deadline = Instant::now().checked_add(Duration::from_millis(input.timeout_ms));
        loop {
            let notified = self.message_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            self.ensure_loaded().await?;
            let pending = self.pending(item_id.as_deref(), limit).await;
            if !pending.messages.is_empty() {
                return Ok(WaitForMessagesResult {
                    status: "messages".to_string(),
                    messages: pending.messages,
                    pending_count: pending.pending_count,
                });
            }
            if self.stopped.load(Ordering::SeqCst) {
                return Ok(WaitForMessagesResult {
                    status: "timeout".to_string(),
                    messages: pending.messages,
                    pending_count: pending.pending_count,
                });
            }
            let remaining = match deadline {
                Some(deadline) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Ok(WaitForMessagesResult {
                            status: "timeout".to_string(),
                            messages: pending.messages,
                            pending_count: pending.pending_count,
                        });
                    }
                    remaining
                }
                None => Duration::from_secs(60 * 60 * 24 * 365),
            };
            tokio::select! {
                _ = &mut notified => {}
                _ = tokio::time::sleep(remaining) => {}
            }
        }
    }

    pub async fn ack_messages(&self, input: AckMessagesInput) -> XResult<AckMessagesResult> {
        let mut ids: Vec<String> = Vec::new();
        if let Some(raw_ids) = input.ids {
            let mut seen = HashSet::new();
            for raw in raw_ids {
                let id = raw.trim().to_string();
                if id.is_empty() {
                    continue;
                }
                if seen.insert(id.clone()) {
                    ids.push(id);
                }
            }
        }
        let item_id = resolve_item_id(input.id_or_url.as_deref())?;
        if ids.is_empty() && item_id.is_none() {
            return Err(XianyuError::new(
                codes::INVALID_ACK,
                "ack requires message ids or an idOrUrl conversation selector",
            ));
        }
        self.ensure_loaded().await?;
        let acked_at = self.now_iso();
        let mut acked_ids: Vec<String> = Vec::new();
        let pending_count = {
            let mut state = self.state.lock().await;
            let Some(data) = state.data.as_mut() else {
                return Ok(AckMessagesResult {
                    acked: 0,
                    acked_ids: Vec::new(),
                    pending_count: 0,
                });
            };
            for message in data.messages.iter_mut() {
                if message.acked_at.is_some() {
                    continue;
                }
                let by_id = ids.iter().any(|id| id == &message.id);
                let by_conversation = item_id
                    .as_deref()
                    .map(|selected| message.item_id == selected)
                    .unwrap_or(false);
                if by_id || by_conversation {
                    message.acked_at = Some(acked_at.clone());
                    acked_ids.push(message.id.clone());
                }
            }
            if !acked_ids.is_empty() {
                prune_messages(&mut data.messages, self.max_messages);
            }
            data.messages
                .iter()
                .filter(|message| message.acked_at.is_none())
                .count()
        };
        if !acked_ids.is_empty() {
            self.persist().await?;
            self.notify_waiters();
        }
        Ok(AckMessagesResult {
            acked: acked_ids.len(),
            acked_ids,
            pending_count,
        })
    }

    pub async fn status(&self) -> XResult<InboxStatus> {
        self.ensure_loaded().await?;
        let state = self.state.lock().await;
        let data = state.data.as_ref();
        let conversations: Vec<ConversationView> = match data {
            Some(data) => data
                .conversations
                .iter()
                .map(|(_, conversation)| Self::view_of(conversation, Some(data)))
                .collect(),
            None => Vec::new(),
        };
        let pending_count = data
            .map(|data| {
                data.messages
                    .iter()
                    .filter(|message| message.acked_at.is_none())
                    .count()
            })
            .unwrap_or(0);
        Ok(InboxStatus {
            watcher: InboxWatcherStatus {
                running: self.started.load(Ordering::SeqCst)
                    && !self.stopped.load(Ordering::SeqCst),
                polling: self.polling.load(Ordering::SeqCst),
                interval_ms: self.poll_interval_ms,
                max_watched: self.max_watched,
            },
            conversations,
            pending_count,
        })
    }

    fn now_utc(&self) -> DateTime<Utc> {
        match &self.now {
            Some(now) => now(),
            None => Utc::now(),
        }
    }

    fn now_iso(&self) -> String {
        format_iso(self.now_utc())
    }

    async fn ensure_loaded(&self) -> XResult<()> {
        {
            let state = self.state.lock().await;
            if state.data.is_some() {
                return Ok(());
            }
            if let Some(message) = &state.load_error {
                return Err(XianyuError::generic(message.clone()));
            }
        }
        let _load_guard = self.load_lock.lock().await;
        {
            let state = self.state.lock().await;
            if state.data.is_some() {
                return Ok(());
            }
            if let Some(message) = &state.load_error {
                return Err(XianyuError::generic(message.clone()));
            }
        }
        let result = if self.in_memory {
            Ok(empty_inbox())
        } else {
            load_inbox_file(&self.store_path).await
        };
        let mut state = self.state.lock().await;
        match result {
            Ok(mut data) => {
                prune_messages(&mut data.messages, self.max_messages);
                state.data = Some(data);
                Ok(())
            }
            Err(error) => {
                state.load_error = Some(error.message.clone());
                Err(error)
            }
        }
    }

    async fn persist(&self) -> XResult<()> {
        if self.in_memory {
            return Ok(());
        }
        let _guard = self.save_lock.lock().await;
        let snapshot = {
            let state = self.state.lock().await;
            match &state.data {
                Some(data) => serde_json::to_string_pretty(data).map_err(|error| {
                    XianyuError::generic(format!("Failed to serialize Xianyu inbox store: {error}"))
                })?,
                None => return Ok(()),
            }
        };
        let path = &self.store_path;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await.map_err(|error| {
                    XianyuError::generic(format!(
                        "Failed to create Xianyu inbox directory {}: {error}",
                        parent.display()
                    ))
                })?;
            }
        }
        let counter = self.save_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let mut tmp_name = path.as_os_str().to_os_string();
        tmp_name.push(format!(".{}.{}.tmp", std::process::id(), counter));
        let tmp_path = PathBuf::from(tmp_name);
        tokio::fs::write(&tmp_path, snapshot.as_bytes())
            .await
            .map_err(|error| {
                XianyuError::generic(format!(
                    "Failed to write Xianyu inbox store temp file {}: {error}",
                    tmp_path.display()
                ))
            })?;
        tokio::fs::rename(&tmp_path, path).await.map_err(|error| {
            XianyuError::generic(format!(
                "Failed to replace Xianyu inbox store {}: {error}",
                path.display()
            ))
        })?;
        Ok(())
    }

    fn is_running(&self) -> bool {
        self.started.load(Ordering::SeqCst) && !self.stopped.load(Ordering::SeqCst)
    }

    fn is_scheduler_active(&self, generation: u64) -> bool {
        self.is_running() && self.generation.load(Ordering::SeqCst) == generation
    }

    fn trigger_poll_soon(&self) {
        if !self.is_running() {
            return;
        }
        self.poll_soon.store(true, Ordering::SeqCst);
        self.scheduler_wake.notify_waiters();
    }

    fn notify_waiters(&self) {
        self.message_notify.notify_waiters();
    }

    async fn scheduler_loop(self: Arc<Self>, generation: u64) {
        let mut delay = Duration::ZERO;
        loop {
            if !self.is_scheduler_active(generation) {
                break;
            }
            let immediate = self.poll_soon.swap(false, Ordering::SeqCst);
            let wait = if immediate { Duration::ZERO } else { delay };
            if wait.is_zero() {
                tokio::task::yield_now().await;
                if !self.is_scheduler_active(generation) {
                    break;
                }
            } else {
                let notified = self.scheduler_wake.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                if !self.is_scheduler_active(generation) {
                    break;
                }
                if !self.poll_soon.load(Ordering::SeqCst) {
                    tokio::select! {
                        _ = &mut notified => {}
                        _ = tokio::time::sleep(wait) => {}
                    }
                }
                let _ = self.poll_soon.swap(false, Ordering::SeqCst);
                if !self.is_scheduler_active(generation) {
                    break;
                }
            }
            let started_at = Instant::now();
            if let Err(error) = self.poll_once().await {
                eprintln!("[xianyu-inbox] poll failed: {}", error.message);
            }
            if !self.is_scheduler_active(generation) {
                break;
            }
            let elapsed_ms = started_at.elapsed().as_millis().min(u64::MAX as u128) as u64;
            delay = Duration::from_millis(self.poll_interval_ms.saturating_sub(elapsed_ms));
        }
    }

    async fn poll_conversation(&self, conversation: WatchedConversation) -> XResult<()> {
        let item_id = conversation.item_id.clone();
        let signature_before = conversation_persist_signature(&conversation);
        let chat =
            match (self.read_chat)(item_id.clone(), conversation.conversation_id.clone()).await {
                Ok(chat) => chat,
                Err(error) => {
                    return self
                        .record_poll_failure(&item_id, &conversation, &error, &signature_before)
                        .await;
                }
            };

        let polled = {
            let mut state = self.state.lock().await;
            let Some(data) = state.data.as_mut() else {
                return Ok(());
            };
            let stored = data.conversation(&item_id).cloned();
            let mut working = stored.clone().unwrap_or_else(|| conversation.clone());
            let current: Vec<ChatMessage> =
                last_messages(&chat.messages, MAX_SNAPSHOT_MESSAGES).to_vec();
            let mut incoming: Vec<ChatMessage> = Vec::new();

            if !working.seeded {
                if let Some(seed_text) = working.seed_after_me_text.clone() {
                    if !seed_text.is_empty() {
                        let target = normalize_message_for_compare(&seed_text);
                        let mut last_me_index: Option<usize> = None;
                        for index in (0..current.len()).rev() {
                            let message = &current[index];
                            if message.sender == "me"
                                && normalize_message_for_compare(&message.text) == target
                            {
                                last_me_index = Some(index);
                                break;
                            }
                        }
                        if let Some(index) = last_me_index {
                            incoming = current[index + 1..]
                                .iter()
                                .filter(|message| message.sender == "seller")
                                .cloned()
                                .collect();
                        }
                    }
                }
                working.seeded = true;
                working.seed_after_me_text = None;
                working.snapshot = current.iter().map(message_fingerprint).collect();
            } else {
                let appended = diff_new_messages(&working.snapshot, &current);
                incoming = appended
                    .into_iter()
                    .filter(|message| message.sender == "seller")
                    .collect();
                working.snapshot = current.iter().map(message_fingerprint).collect();
            }

            if chat.seller_id.is_some() {
                working.seller_id = chat.seller_id.clone();
            }
            if chat.seller_name.is_some() {
                working.seller_name = chat.seller_name.clone();
            }
            if chat.conversation_id.is_some() {
                working.conversation_id = chat.conversation_id.clone();
            }
            working.last_polled_at = Some(self.now_iso());
            working.last_error = None;
            working.failure_count = 0;
            working.next_attempt_at = None;

            let has_incoming = !incoming.is_empty();
            let mut messages_changed = false;
            if has_incoming {
                let received_at = self.now_iso();
                for message in &incoming {
                    let seq = data.next_seq;
                    data.next_seq = data.next_seq.saturating_add(1);
                    data.messages.push(InboxMessage {
                        id: format!("msg-{seq}"),
                        item_id: working.item_id.clone(),
                        seller_id: working.seller_id.clone(),
                        seller_name: working.seller_name.clone(),
                        conversation_id: working.conversation_id.clone(),
                        sender: message.sender.clone(),
                        text: message.text.clone(),
                        time: message.time.clone(),
                        status: message.status.clone(),
                        message_id: message.message_id.clone(),
                        received_at: received_at.clone(),
                        acked_at: None,
                    });
                }
                messages_changed = true;
            }
            if prune_messages(&mut data.messages, self.max_messages) {
                messages_changed = true;
            }
            let signature_after = conversation_persist_signature(&working);
            if stored.is_some() {
                data.upsert_conversation(&item_id, working.clone());
            }
            (
                working,
                messages_changed || signature_after != signature_before,
                has_incoming,
            )
        };

        let (working, should_persist, has_incoming) = polled;
        if should_persist {
            if let Err(error) = self.persist().await {
                return self
                    .record_poll_failure(&item_id, &working, &error, &signature_before)
                    .await;
            }
        }
        if has_incoming {
            self.notify_waiters();
        }
        Ok(())
    }

    async fn record_poll_failure(
        &self,
        item_id: &str,
        base: &WatchedConversation,
        error: &XianyuError,
        signature_before: &str,
    ) -> XResult<()> {
        let should_persist = {
            let mut state = self.state.lock().await;
            let Some(data) = state.data.as_mut() else {
                return Ok(());
            };
            let mut working = data
                .conversation(item_id)
                .cloned()
                .unwrap_or_else(|| base.clone());
            working.failure_count = working.failure_count.saturating_add(1).max(1);
            working.last_error = Some(error.message.clone());
            let blocked = error.code == codes::BLOCKED;
            let base_delay = if blocked {
                self.poll_interval_ms.max(BLOCKED_BACKOFF_BASE_MS)
            } else {
                self.poll_interval_ms
            };
            let exponent = (working.failure_count - 1).min(5) as u32;
            let delay = base_delay
                .saturating_mul(1u64 << exponent)
                .min(MAX_BACKOFF_MS);
            let next_attempt = self.now_utc() + ChronoDuration::milliseconds(delay as i64);
            working.next_attempt_at = Some(format_iso(next_attempt));
            let changed = conversation_persist_signature(&working) != signature_before;
            if data.has_conversation(item_id) {
                data.upsert_conversation(item_id, working);
            }
            changed
        };
        if should_persist {
            self.persist().await?;
        }
        Ok(())
    }

    async fn pending(&self, item_id: Option<&str>, limit: usize) -> ReadInboxResult {
        let state = self.state.lock().await;
        pending_from(state.data.as_ref(), item_id, limit)
    }

    async fn get_conversation(&self, item_id: &str) -> Option<WatchedConversation> {
        let state = self.state.lock().await;
        state
            .data
            .as_ref()
            .and_then(|data| data.conversation(item_id).cloned())
    }

    async fn conversation_count(&self) -> usize {
        let state = self.state.lock().await;
        state
            .data
            .as_ref()
            .map(|data| data.conversations.len())
            .unwrap_or(0)
    }

    async fn view_for(&self, fallback: &WatchedConversation) -> ConversationView {
        let state = self.state.lock().await;
        let data = state.data.as_ref();
        let conversation = data
            .and_then(|data| data.conversation(&fallback.item_id))
            .unwrap_or(fallback);
        Self::view_of(conversation, data)
    }

    fn view_of(
        conversation: &WatchedConversation,
        data: Option<&InboxFileData>,
    ) -> ConversationView {
        let pending_count = data
            .map(|data| {
                data.messages
                    .iter()
                    .filter(|message| {
                        message.acked_at.is_none() && message.item_id == conversation.item_id
                    })
                    .count()
            })
            .unwrap_or(0);
        ConversationView {
            item_id: conversation.item_id.clone(),
            seller_id: conversation.seller_id.clone(),
            seller_name: conversation.seller_name.clone(),
            conversation_id: conversation.conversation_id.clone(),
            watched_at: conversation.watched_at.clone(),
            seeded: conversation.seeded,
            last_polled_at: conversation.last_polled_at.clone(),
            last_error: conversation.last_error.clone(),
            pending_count,
        }
    }
}

async fn load_inbox_file(store_path: &Path) -> XResult<InboxFileData> {
    let text = match tokio::fs::read_to_string(store_path).await {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(empty_inbox()),
        Err(error) => return Err(store_load_error(store_path, &error.to_string())),
    };
    let raw: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => return Err(store_load_error(store_path, &error.to_string())),
    };
    validate_inbox_file(&raw).map_err(|reason| store_load_error(store_path, &reason))
}

fn store_load_error(store_path: &Path, reason: &str) -> XianyuError {
    XianyuError::new(
        codes::GENERIC,
        format!(
            "Failed to load Xianyu inbox store at {}: {reason}",
            store_path.display()
        ),
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Mutex as StdMutex;

    use serde_json::json;
    use tempfile::TempDir;
    use tokio::sync::oneshot;

    fn make_chat(item_id: &str, messages: Vec<ChatMessage>) -> ItemChatResult {
        ItemChatResult {
            item_id: item_id.to_string(),
            seller_id: Some("seller-1".to_string()),
            seller_name: Some("卖家".to_string()),
            conversation_id: Some("chat-1".to_string()),
            url: "https://www.goofish.com/im?conversationId=chat-1".to_string(),
            messages,
            fetched_at: "2026-12-16T00:00:00.000Z".to_string(),
        }
    }

    fn message(sender: &str, text: &str, time: &str) -> ChatMessage {
        ChatMessage {
            sender: sender.to_string(),
            text: text.to_string(),
            time: Some(time.to_string()),
            status: None,
            message_id: None,
        }
    }

    struct SharedChat {
        inner: StdMutex<ItemChatResult>,
    }

    impl SharedChat {
        fn new(chat: ItemChatResult) -> Arc<Self> {
            Arc::new(Self {
                inner: StdMutex::new(chat),
            })
        }

        fn get(&self) -> ItemChatResult {
            self.inner.lock().unwrap().clone()
        }

        fn set(&self, chat: ItemChatResult) {
            *self.inner.lock().unwrap() = chat;
        }
    }

    fn boxed_chat(chat: ItemChatResult) -> BoxFuture<'static, XResult<ItemChatResult>> {
        Box::pin(async move { Ok(chat) })
    }

    fn chat_reader(shared: &Arc<SharedChat>) -> ReadChatFn {
        let shared = Arc::clone(shared);
        Arc::new(move |_item_id: String, _conversation_id: Option<String>| boxed_chat(shared.get()))
    }

    struct FakeClock {
        millis: StdMutex<i64>,
    }

    impl FakeClock {
        fn new(iso: &str) -> Arc<Self> {
            Arc::new(Self {
                millis: StdMutex::new(parse_iso_millis(iso).unwrap()),
            })
        }

        fn advance(&self, millis: i64) {
            *self.millis.lock().unwrap() += millis;
        }

        fn now(&self) -> DateTime<Utc> {
            let millis = *self.millis.lock().unwrap();
            DateTime::<Utc>::from_timestamp_millis(millis).unwrap()
        }

        fn now_fn(self: &Arc<Self>) -> Option<Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>> {
            let clock = Arc::clone(self);
            let now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync> = Arc::new(move || clock.now());
            Some(now)
        }
    }

    fn temp_store() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let store_path = dir.path().join("nested").join("inbox.json");
        (dir, store_path)
    }

    fn test_options(store_path: impl Into<PathBuf>, read_chat: ReadChatFn) -> InboxOptions {
        let mut options = InboxOptions::new(store_path, read_chat);
        options.poll_interval_ms = 1000;
        options
    }

    fn read_store(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn texts(messages: &[InboxMessage]) -> Vec<&str> {
        messages
            .iter()
            .map(|message| message.text.as_str())
            .collect()
    }

    fn stored_texts(store: &Value) -> Vec<String> {
        store["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["text"].as_str().unwrap().to_string())
            .collect()
    }

    async fn wait_until<F, Fut>(mut condition: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if condition().await {
                return;
            }
            assert!(Instant::now() < deadline, "condition was not met in time");
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }

    fn current_first() -> ChatMessage {
        ChatMessage {
            sender: "seller".to_string(),
            text: "第二条".to_string(),
            time: Some("10:01".to_string()),
            status: None,
            message_id: Some("m-2".to_string()),
        }
    }

    #[test]
    fn diff_new_messages_finds_appended_messages_including_repeated_text_and_trimmed_windows() {
        let current = vec![
            message("me", "你好", "10:00"),
            message("seller", "在的", "10:01"),
            message("seller", "在的", "10:01"),
            message("me", "好的", "10:02"),
        ];

        let empty = diff_new_messages(&[], &current);
        assert_eq!(empty.len(), 4);

        let fingerprints: Vec<String> = current.iter().map(message_fingerprint).collect();
        let unchanged = diff_new_messages(&fingerprints, &current);
        assert!(unchanged.is_empty());

        let mut appended = current.clone();
        appended.push(message("seller", "在的", "10:03"));
        let next = diff_new_messages(&fingerprints, &appended);
        assert_eq!(next, vec![message("seller", "在的", "10:03")]);

        let previous_keys: Vec<String> = current[..3].iter().map(message_fingerprint).collect();
        let trimmed_current = vec![
            current[1].clone(),
            current[2].clone(),
            message("seller", "新消息", "10:03"),
        ];
        let trimmed = diff_new_messages(&previous_keys, &trimmed_current);
        assert_eq!(trimmed, vec![message("seller", "新消息", "10:03")]);

        let reordered = vec![
            current[3].clone(),
            current[0].clone(),
            current[1].clone(),
            current[2].clone(),
        ];
        let reordered_diff = diff_new_messages(&fingerprints, &reordered);
        assert!(reordered_diff.is_empty());

        let status_only: Vec<ChatMessage> = current
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                if index == 3 {
                    ChatMessage {
                        status: Some("read".to_string()),
                        ..entry.clone()
                    }
                } else {
                    entry.clone()
                }
            })
            .collect();
        let status_diff = diff_new_messages(&fingerprints, &status_only);
        assert!(status_diff.is_empty());
    }

    #[test]
    fn diff_new_messages_prefers_stable_message_ids_and_conservatively_deduplicates_without_ids() {
        let previous = [
            ChatMessage {
                message_id: Some("m-1".to_string()),
                ..message("seller", "第一条", "10:00")
            },
            ChatMessage {
                message_id: Some("m-2".to_string()),
                ..message("seller", "第二条", "10:01")
            },
        ];
        let previous_keys: Vec<String> = previous.iter().map(message_fingerprint).collect();

        let time_changed = vec![
            ChatMessage {
                status: Some("read".to_string()),
                message_id: Some("m-2".to_string()),
                ..message("seller", "第二条", "10:09")
            },
            ChatMessage {
                message_id: Some("m-1".to_string()),
                ..message("seller", "第一条", "昨天")
            },
        ];
        let time_changed_diff = diff_new_messages(&previous_keys, &time_changed);
        assert!(time_changed_diff.is_empty());

        let mut added = time_changed.clone();
        added.push(ChatMessage {
            message_id: Some("m-3".to_string()),
            ..message("seller", "第二条", "10:09")
        });
        let added_diff = diff_new_messages(&previous_keys, &added);
        assert_eq!(added_diff, vec![added[2].clone()]);

        let legacy_snapshot = vec!["seller\u{0000}第一条\u{0000}10:00".to_string()];
        let with_id = ChatMessage {
            message_id: Some("m-1".to_string()),
            ..message("seller", "第一条", "10:00")
        };
        let legacy_diff = diff_new_messages(&legacy_snapshot, &[with_id]);
        assert!(legacy_diff.is_empty());

        let once = [message("seller", "在的", "10:01")];
        let twice = vec![once[0].clone(), message("seller", "在的", "10:01")];
        let once_keys: Vec<String> = once.iter().map(message_fingerprint).collect();
        let twice_diff = diff_new_messages(&once_keys, &twice);
        assert_eq!(twice_diff, vec![twice[1].clone()]);

        let changed_time_without_id = vec![message("seller", "在的", "10:05")];
        let changed_time_diff = diff_new_messages(&once_keys, &changed_time_without_id);
        assert!(changed_time_diff.is_empty());

        let partial_overlap = vec![current_first(), message("seller", "新来的", "10:03")];
        let partial_diff = diff_new_messages(&previous_keys, &partial_overlap);
        assert_eq!(partial_diff, vec![partial_overlap[1].clone()]);
    }

    #[tokio::test]
    async fn watch_records_baseline_and_polling_appends_only_new_incoming_messages() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat(
            "1100",
            vec![
                message("me", "你好，还在吗", "10:00"),
                message("seller", "在的", "10:01"),
            ],
        ));
        let clock = FakeClock::new("2026-12-16T00:00:00.000Z");
        let mut options = test_options(&store_path, chat_reader(&shared));
        options.now = clock.now_fn();
        let controller = InboxController::new(options);

        let watched = controller.watch("1100").await.unwrap();
        assert_eq!(watched.item_id, "1100");
        assert!(watched.seeded);
        assert_eq!(watched.pending_count, 0);
        assert!(controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap()
            .messages
            .is_empty());

        shared.set(make_chat(
            "1100",
            vec![
                message("me", "你好，还在吗", "10:00"),
                message("seller", "在的", "10:01"),
                message("me", "包邮吗", "10:02"),
                ChatMessage {
                    status: Some("unread".to_string()),
                    message_id: Some("m-2".to_string()),
                    ..message("seller", "包的", "10:03")
                },
            ],
        ));
        clock.advance(1000);
        controller.poll_once().await.unwrap();

        let first = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(first.pending_count, 1);
        assert_eq!(first.messages[0].text, "包的");
        assert_eq!(first.messages[0].sender, "seller");
        assert_eq!(first.messages[0].status.as_deref(), Some("unread"));
        assert_eq!(first.messages[0].message_id.as_deref(), Some("m-2"));
        assert_eq!(first.messages[0].seller_name.as_deref(), Some("卖家"));

        clock.advance(1000);
        controller.poll_once().await.unwrap();
        assert_eq!(
            controller
                .read_inbox(ReadInboxInput::default())
                .await
                .unwrap()
                .pending_count,
            1
        );

        shared.set(make_chat(
            "1100",
            vec![
                message("me", "你好，还在吗", "10:00"),
                message("seller", "在的", "10:01"),
                message("me", "包邮吗", "10:02"),
                ChatMessage {
                    status: Some("read".to_string()),
                    message_id: Some("m-2".to_string()),
                    ..message("seller", "包的", "10:03")
                },
                message("seller", "今天能发", "10:04"),
            ],
        ));
        clock.advance(1000);
        controller.poll_once().await.unwrap();
        let second = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(second.pending_count, 2);
        assert_eq!(texts(&second.messages), vec!["包的", "今天能发"]);

        let acked = controller
            .ack_messages(AckMessagesInput {
                ids: Some(vec![second.messages[0].id.clone()]),
                id_or_url: None,
            })
            .await
            .unwrap();
        assert_eq!(acked.acked, 1);
        assert_eq!(acked.pending_count, 1);
        let remaining = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&remaining.messages), vec!["今天能发"]);

        let acked_all = controller
            .ack_messages(AckMessagesInput {
                ids: None,
                id_or_url: Some("https://www.goofish.com/item?id=1100".to_string()),
            })
            .await
            .unwrap();
        assert_eq!(acked_all.acked, 1);
        assert_eq!(acked_all.pending_count, 0);

        let unwatched = controller.unwatch("1100").await.unwrap();
        assert!(unwatched.removed);
        assert_eq!(controller.status().await.unwrap().conversations.len(), 0);
    }

    #[tokio::test]
    async fn ensure_watched_seeds_after_the_sent_message_and_captures_replies_without_replaying_history(
    ) {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("2200", vec![]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));

        let watched = controller
            .ensure_watched("2200", Some("  还在吗 "))
            .await
            .unwrap()
            .unwrap();
        assert!(!watched.seeded);

        shared.set(make_chat(
            "2200",
            vec![
                message("seller", "旧消息", "09:00"),
                message("me", "还在吗", "10:00"),
                message("seller", "在的，刚看到", "10:01"),
            ],
        ));
        controller.poll_once().await.unwrap();

        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(inbox.pending_count, 1);
        assert_eq!(inbox.messages[0].text, "在的，刚看到");
        let status = controller.status().await.unwrap();
        assert!(status.conversations[0].seeded);
    }

    #[tokio::test]
    async fn inbox_persists_messages_and_acknowledgements_across_controller_instances() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat(
            "3300",
            vec![message("seller", "第一条", "10:00")],
        ));
        let first = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        first.watch("3300").await.unwrap();
        shared.set(make_chat(
            "3300",
            vec![
                message("seller", "第一条", "10:00"),
                message("seller", "第二条", "10:05"),
            ],
        ));
        first.poll_once().await.unwrap();
        assert_eq!(
            first
                .read_inbox(ReadInboxInput::default())
                .await
                .unwrap()
                .pending_count,
            1
        );
        let stored = read_store(&store_path);
        let top_keys: Vec<&str> = stored
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            top_keys,
            vec!["version", "nextSeq", "conversations", "messages"]
        );
        let conversation_keys: Vec<&str> = stored["conversations"]["3300"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            conversation_keys,
            vec![
                "itemId",
                "sellerId",
                "sellerName",
                "conversationId",
                "watchedAt",
                "seeded",
                "snapshot",
                "seedAfterMeText",
                "lastPolledAt",
                "lastError",
                "failureCount",
                "nextAttemptAt"
            ]
        );
        let message_keys: Vec<&str> = stored["messages"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            message_keys,
            vec![
                "id",
                "itemId",
                "sellerId",
                "sellerName",
                "conversationId",
                "sender",
                "text",
                "time",
                "status",
                "messageId",
                "receivedAt",
                "ackedAt"
            ]
        );
        assert!(stored["messages"][0]["status"].is_null());
        assert!(stored["messages"][0]["messageId"].is_null());
        assert!(stored["messages"][0]["ackedAt"].is_null());

        let second = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        let loaded = second.read_inbox(ReadInboxInput::default()).await.unwrap();
        assert_eq!(loaded.pending_count, 1);
        assert_eq!(loaded.messages[0].text, "第二条");
        assert_eq!(
            second.status().await.unwrap().conversations[0].item_id,
            "3300"
        );

        second
            .ack_messages(AckMessagesInput {
                ids: Some(vec![loaded.messages[0].id.clone()]),
                id_or_url: None,
            })
            .await
            .unwrap();
        shared.set(make_chat(
            "3300",
            vec![
                message("seller", "第一条", "10:00"),
                message("seller", "第二条", "10:05"),
                message("seller", "第三条", "10:06"),
            ],
        ));
        second.poll_once().await.unwrap();
        let after = second.read_inbox(ReadInboxInput::default()).await.unwrap();
        assert_eq!(texts(&after.messages), vec!["第三条"]);
    }

    #[tokio::test]
    async fn wait_for_messages_resolves_when_polling_appends_a_message_and_times_out_when_idle() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("4400", vec![message("seller", "基线", "09:00")]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        controller.watch("4400").await.unwrap();

        let timed_out = controller
            .wait_for_messages(WaitForMessagesInput {
                id_or_url: None,
                limit: None,
                timeout_ms: 30,
            })
            .await
            .unwrap();
        assert_eq!(timed_out.status, "timeout");
        assert_eq!(timed_out.pending_count, 0);

        let waiter = {
            let controller = Arc::clone(&controller);
            tokio::spawn(async move {
                controller
                    .wait_for_messages(WaitForMessagesInput {
                        id_or_url: Some("4400".to_string()),
                        limit: None,
                        timeout_ms: 2000,
                    })
                    .await
            })
        };
        shared.set(make_chat(
            "4400",
            vec![
                message("seller", "基线", "09:00"),
                message("seller", "新回复", "10:00"),
            ],
        ));
        controller.poll_once().await.unwrap();
        let result = waiter.await.unwrap().unwrap();
        assert_eq!(result.status, "messages");
        assert_eq!(result.pending_count, 1);
        assert_eq!(result.messages[0].text, "新回复");

        controller
            .ack_messages(AckMessagesInput {
                ids: Some(vec![result.messages[0].id.clone()]),
                id_or_url: None,
            })
            .await
            .unwrap();
        controller.stop().await;
        let stopped = controller
            .wait_for_messages(WaitForMessagesInput {
                id_or_url: None,
                limit: None,
                timeout_ms: 1000,
            })
            .await
            .unwrap();
        assert_eq!(stopped.status, "timeout");
    }

    #[tokio::test]
    async fn watch_enforces_the_conversation_limit_and_ack_requires_a_selector() {
        let (_temp, store_path) = temp_store();
        let read: ReadChatFn = Arc::new(|item_id: String, _conversation_id: Option<String>| {
            boxed_chat(make_chat(&item_id, vec![]))
        });
        let mut options = test_options(&store_path, read);
        options.max_watched = 1;
        let controller = InboxController::new(options);

        controller.watch("1").await.unwrap();
        let error = controller.watch("2").await.unwrap_err();
        assert_eq!(error.code, "watch_limit_reached");
        assert_eq!(
            error.message,
            "At most 1 conversations can be watched at once"
        );
        assert!(controller
            .ensure_watched("3", None)
            .await
            .unwrap()
            .is_none());
        let error = controller
            .ack_messages(AckMessagesInput::default())
            .await
            .unwrap_err();
        assert_eq!(error.code, "invalid_ack");
    }

    #[tokio::test]
    async fn polling_enqueues_only_seller_messages() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("7000", vec![]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        controller.watch("7000").await.unwrap();
        shared.set(make_chat(
            "7000",
            vec![
                message("me", "我发的", "10:00"),
                message("unknown", "系统提示", "10:01"),
                message("seller", "卖家回复", "10:02"),
            ],
        ));
        controller.poll_once().await.unwrap();
        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&inbox.messages), vec!["卖家回复"]);
    }

    #[tokio::test]
    async fn polling_passes_the_saved_conversation_id_so_delisted_chats_can_recover() {
        let (_temp, store_path) = temp_store();
        let baseline = vec![message("seller", "基线", "09:00")];
        let seen: Arc<StdMutex<Vec<Option<String>>>> = Arc::new(StdMutex::new(Vec::new()));
        let delisted = Arc::new(AtomicBool::new(false));
        let read: ReadChatFn = {
            let seen = Arc::clone(&seen);
            let delisted = Arc::clone(&delisted);
            let baseline = baseline.clone();
            Arc::new(
                move |item_id: String,
                      conversation_id: Option<String>|
                      -> BoxFuture<'static, XResult<ItemChatResult>> {
                    seen.lock().unwrap().push(conversation_id.clone());
                    let is_delisted = delisted.load(Ordering::SeqCst);
                    if is_delisted && conversation_id.is_none() {
                        return Box::pin(async move { Err(XianyuError::generic("item delisted")) });
                    }
                    let mut messages = baseline.clone();
                    if is_delisted {
                        messages.push(message("seller", "下架后回复", "10:00"));
                    }
                    boxed_chat(make_chat(&item_id, messages))
                },
            )
        };
        let controller = InboxController::new(test_options(&store_path, read));
        controller.watch("6600").await.unwrap();
        assert_eq!(seen.lock().unwrap()[0], None);

        delisted.store(true, Ordering::SeqCst);
        controller.poll_once().await.unwrap();
        assert_eq!(seen.lock().unwrap()[1], Some("chat-1".to_string()));
        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&inbox.messages), vec!["下架后回复"]);
    }

    #[tokio::test]
    async fn concurrent_watch_calls_recheck_capacity_after_read_chat_resolves() {
        let (_temp, store_path) = temp_store();
        let resolvers: Arc<StdMutex<HashMap<String, oneshot::Sender<ItemChatResult>>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        let read: ReadChatFn = {
            let resolvers = Arc::clone(&resolvers);
            Arc::new(
                move |item_id: String,
                      _conversation_id: Option<String>|
                      -> BoxFuture<'static, XResult<ItemChatResult>> {
                    let (sender, receiver) = oneshot::channel::<ItemChatResult>();
                    resolvers.lock().unwrap().insert(item_id.clone(), sender);
                    Box::pin(async move {
                        match receiver.await {
                            Ok(chat) => Ok(chat),
                            Err(_) => Err(XianyuError::generic("watch resolver dropped")),
                        }
                    })
                },
            )
        };
        let mut options = test_options(&store_path, read);
        options.max_watched = 1;
        let controller = InboxController::new(options);

        let first = {
            let controller = Arc::clone(&controller);
            tokio::spawn(async move { controller.watch("1").await })
        };
        let second = {
            let controller = Arc::clone(&controller);
            tokio::spawn(async move { controller.watch("2").await })
        };
        wait_until(|| {
            let resolvers = Arc::clone(&resolvers);
            async move { resolvers.lock().unwrap().len() >= 2 }
        })
        .await;

        resolvers
            .lock()
            .unwrap()
            .remove("1")
            .unwrap()
            .send(make_chat("1", vec![]))
            .unwrap();
        wait_until(|| {
            let controller = Arc::clone(&controller);
            async move {
                controller
                    .status()
                    .await
                    .unwrap()
                    .conversations
                    .iter()
                    .any(|conversation| conversation.item_id == "1")
            }
        })
        .await;
        resolvers
            .lock()
            .unwrap()
            .remove("2")
            .unwrap()
            .send(make_chat("2", vec![]))
            .unwrap();

        let first_result = first.await.unwrap();
        assert!(first_result.is_ok());
        let second_result = second.await.unwrap();
        let error = second_result.unwrap_err();
        assert_eq!(error.code, "watch_limit_reached");
    }

    #[tokio::test]
    async fn avoid_unnecessary_persists_when_nothing_substantive_changed() {
        let (_temp, store_path) = temp_store();
        let clock = FakeClock::new("2026-12-16T00:00:00.000Z");
        let shared = SharedChat::new(make_chat("7700", vec![message("seller", "基线", "09:00")]));
        let mut options = test_options(&store_path, chat_reader(&shared));
        options.now = clock.now_fn();
        let controller = InboxController::new(options);
        controller.watch("7700").await.unwrap();

        let store_after_watch = read_store(&store_path);
        assert_eq!(
            store_after_watch["conversations"]["7700"]["lastPolledAt"].as_str(),
            Some("2026-12-16T00:00:00.000Z")
        );

        clock.advance(5000);
        controller.poll_once().await.unwrap();
        let store_after_idle = read_store(&store_path);
        assert_eq!(
            store_after_idle["conversations"]["7700"]["lastPolledAt"].as_str(),
            Some("2026-12-16T00:00:00.000Z")
        );
        assert_eq!(
            controller.status().await.unwrap().conversations[0]
                .last_polled_at
                .as_deref(),
            Some("2026-12-16T00:00:05.000Z")
        );
        assert_eq!(
            store_after_idle["messages"]
                .as_array()
                .map(|items| items.len()),
            Some(0)
        );

        shared.set(make_chat(
            "7700",
            vec![
                message("seller", "基线", "09:00"),
                message("seller", "新回复", "10:00"),
            ],
        ));
        clock.advance(1000);
        controller.poll_once().await.unwrap();
        let store_after_new = read_store(&store_path);
        assert_eq!(
            store_after_new["messages"]
                .as_array()
                .map(|items| items.len()),
            Some(1)
        );
        assert_eq!(
            store_after_new["conversations"]["7700"]["lastPolledAt"].as_str(),
            Some("2026-12-16T00:00:06.000Z")
        );

        let restarted = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        restarted.poll_once().await.unwrap();
        let inbox = restarted
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&inbox.messages), vec!["新回复"]);
    }

    #[tokio::test]
    async fn retention_only_evicts_acknowledged_messages_and_keeps_next_seq_unique() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("8800", vec![]));
        let mut options = test_options(&store_path, chat_reader(&shared));
        options.max_messages = 2;
        let controller = InboxController::new(options);
        controller.watch("8800").await.unwrap();

        let mut chat_messages = vec![
            message("seller", "m1", "10:00"),
            message("seller", "m2", "10:01"),
        ];
        shared.set(make_chat("8800", chat_messages.clone()));
        controller.poll_once().await.unwrap();
        let first = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&first.messages), vec!["m1", "m2"]);

        controller
            .ack_messages(AckMessagesInput {
                ids: Some(
                    first
                        .messages
                        .iter()
                        .map(|entry| entry.id.clone())
                        .collect(),
                ),
                id_or_url: None,
            })
            .await
            .unwrap();

        chat_messages.push(message("seller", "m3", "10:02"));
        shared.set(make_chat("8800", chat_messages.clone()));
        controller.poll_once().await.unwrap();
        let store = read_store(&store_path);
        assert_eq!(stored_texts(&store), vec!["m2", "m3"]);
        assert!(store["messages"][0]["ackedAt"].is_string());

        chat_messages.push(message("seller", "m4", "10:03"));
        shared.set(make_chat("8800", chat_messages.clone()));
        controller.poll_once().await.unwrap();
        let store = read_store(&store_path);
        assert_eq!(stored_texts(&store), vec!["m3", "m4"]);
        assert!(store["messages"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["ackedAt"].is_null()));

        chat_messages.push(message("seller", "m5", "10:04"));
        shared.set(make_chat("8800", chat_messages.clone()));
        controller.poll_once().await.unwrap();
        let store = read_store(&store_path);
        assert_eq!(stored_texts(&store), vec!["m3", "m4", "m5"]);

        let pending = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&pending.messages), vec!["m3", "m4", "m5"]);
        let ids: Vec<&str> = store["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect();
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), ids.len());
        assert!(store["nextSeq"].as_i64().unwrap() > 5);

        let mut restarted_options = test_options(&store_path, chat_reader(&shared));
        restarted_options.max_messages = 2;
        let restarted = InboxController::new(restarted_options);
        let restarted_inbox = restarted
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&restarted_inbox.messages), vec!["m3", "m4", "m5"]);
    }

    #[tokio::test]
    async fn version_1_stores_with_legacy_snapshots_load_and_do_not_replay_old_messages() {
        let (_temp, store_path) = temp_store();
        std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
        std::fs::write(
            &store_path,
            serde_json::to_string(&json!({
                "version": 1,
                "nextSeq": 2,
                "conversations": {
                    "9900": {
                        "itemId": "9900",
                        "sellerId": "seller-1",
                        "sellerName": "卖家",
                        "conversationId": "chat-1",
                        "watchedAt": "2026-12-15T00:00:00.000Z",
                        "seeded": true,
                        "snapshot": ["seller\u{0000}旧消息\u{0000}10:00"],
                        "seedAfterMeText": null,
                        "lastPolledAt": "2026-12-15T00:00:00.000Z",
                        "lastError": null,
                        "failureCount": 0,
                        "nextAttemptAt": null
                    }
                },
                "messages": [
                    {
                        "id": "msg-1",
                        "itemId": "9900",
                        "sellerId": "seller-1",
                        "sellerName": "卖家",
                        "conversationId": "chat-1",
                        "sender": "seller",
                        "text": "旧消息",
                        "time": "10:00",
                        "status": null,
                        "messageId": null,
                        "receivedAt": "2026-12-15T00:00:00.000Z",
                        "ackedAt": null
                    }
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        let shared = SharedChat::new(make_chat(
            "9900",
            vec![
                ChatMessage {
                    message_id: Some("m-old".to_string()),
                    ..message("seller", "旧消息", "10:00")
                },
                ChatMessage {
                    message_id: Some("m-new".to_string()),
                    ..message("seller", "新消息", "10:05")
                },
            ],
        ));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        assert_eq!(
            controller
                .read_inbox(ReadInboxInput::default())
                .await
                .unwrap()
                .pending_count,
            1
        );
        assert_eq!(
            controller.status().await.unwrap().conversations[0]
                .conversation_id
                .as_deref(),
            Some("chat-1")
        );
        controller.poll_once().await.unwrap();
        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(texts(&inbox.messages), vec!["旧消息", "新消息"]);
        let ids: Vec<&str> = inbox
            .messages
            .iter()
            .map(|entry| entry.id.as_str())
            .collect();
        assert_eq!(ids, vec!["msg-1", "msg-2"]);
    }

    #[tokio::test]
    async fn poll_failures_are_recorded_and_backed_off_before_retrying() {
        let (_temp, store_path) = temp_store();
        let clock = FakeClock::new("2026-12-16T00:00:00.000Z");
        let calls = Arc::new(AtomicU64::new(0));
        let read: ReadChatFn = {
            let calls = Arc::clone(&calls);
            Arc::new(
                move |_item_id: String,
                      _conversation_id: Option<String>|
                      -> BoxFuture<'static, XResult<ItemChatResult>> {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async move { Err(XianyuError::generic("chat page exploded")) })
                },
            )
        };
        let mut options = test_options(&store_path, read);
        options.now = clock.now_fn();
        let controller = InboxController::new(options);
        controller.ensure_watched("5500", None).await.unwrap();

        controller.poll_once().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let status = controller.status().await.unwrap();
        assert_eq!(
            status.conversations[0].last_error.as_deref(),
            Some("chat page exploded")
        );

        controller.poll_once().await.unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "backed off conversation should not be retried before nextAttemptAt"
        );

        clock.advance(60_000);
        controller.poll_once().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn blocked_poll_failures_use_the_sixty_second_base_delay_and_exponential_backoff() {
        let (_temp, store_path) = temp_store();
        let clock = FakeClock::new("2026-12-16T00:00:00.000Z");
        let calls = Arc::new(AtomicU64::new(0));
        let read: ReadChatFn = {
            let calls = Arc::clone(&calls);
            Arc::new(
                move |_item_id: String,
                      _conversation_id: Option<String>|
                      -> BoxFuture<'static, XResult<ItemChatResult>> {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Box::pin(async move { Err(XianyuError::new(codes::BLOCKED, "risk control")) })
                },
            )
        };
        let mut options = test_options(&store_path, read);
        options.now = clock.now_fn();
        let controller = InboxController::new(options);
        controller.ensure_watched("1234", None).await.unwrap();

        controller.poll_once().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let store = read_store(&store_path);
        assert_eq!(
            store["conversations"]["1234"]["failureCount"].as_i64(),
            Some(1)
        );
        assert_eq!(
            store["conversations"]["1234"]["lastError"].as_str(),
            Some("risk control")
        );
        assert_eq!(
            store["conversations"]["1234"]["nextAttemptAt"].as_str(),
            Some("2026-12-16T00:01:00.000Z")
        );

        clock.advance(59_999);
        controller.poll_once().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        clock.advance(1);
        controller.poll_once().await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        let store = read_store(&store_path);
        assert_eq!(
            store["conversations"]["1234"]["failureCount"].as_i64(),
            Some(2)
        );
        assert_eq!(
            store["conversations"]["1234"]["nextAttemptAt"].as_str(),
            Some("2026-12-16T00:03:00.000Z")
        );
    }

    #[tokio::test]
    async fn status_surfaces_store_load_errors_with_the_shared_prefix_and_caches_the_failure() {
        let (_temp, store_path) = temp_store();
        std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
        std::fs::write(&store_path, r#"{"version":2}"#).unwrap();
        let shared = SharedChat::new(make_chat("1", vec![]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        let expected = format!(
            "Failed to load Xianyu inbox store at {}: unsupported inbox store version: 2",
            store_path.display()
        );
        let error = controller.status().await.unwrap_err();
        assert_eq!(error.code, codes::GENERIC);
        assert_eq!(error.message, expected);

        std::fs::write(
            &store_path,
            r#"{"version":1,"nextSeq":1,"conversations":{},"messages":[]}"#,
        )
        .unwrap();
        let error = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::GENERIC);
        assert_eq!(error.message, expected);
    }

    #[tokio::test]
    async fn store_validation_rejects_malformed_shapes_and_tolerates_legacy_fields() {
        let (_temp, store_path) = temp_store();
        std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
        let shared = SharedChat::new(make_chat("42", vec![]));

        std::fs::write(&store_path, "[]").unwrap();
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        let error = controller.status().await.unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "Failed to load Xianyu inbox store at {}: inbox store root must be an object",
                store_path.display()
            )
        );

        std::fs::write(
            &store_path,
            r#"{"version":1,"nextSeq":1,"conversations":[],"messages":[]}"#,
        )
        .unwrap();
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        let error = controller.status().await.unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "Failed to load Xianyu inbox store at {}: inbox store is missing conversations or messages",
                store_path.display()
            )
        );

        std::fs::write(
            &store_path,
            r#"{"version":1,"nextSeq":0,"conversations":{"42":{"snapshot":"nope","failureCount":-3,"seeded":false}},"messages":[{"id":1},{"id":"custom-1","itemId":"42","text":"hi","receivedAt":"2026-01-01T00:00:00.000Z","sender":"weird","time":"  ","ackedAt":""},"junk"]}"#,
        )
        .unwrap();
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        let status = controller.status().await.unwrap();
        assert_eq!(status.conversations.len(), 1);
        let conversation = &status.conversations[0];
        assert_eq!(conversation.item_id, "42");
        assert_eq!(conversation.watched_at, "1970-01-01T00:00:00.000Z");
        assert!(!conversation.seeded);
        assert_eq!(conversation.seller_id, None);
        assert_eq!(conversation.pending_count, 1);
        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        assert_eq!(inbox.pending_count, 1);
        assert_eq!(inbox.messages[0].id, "custom-1");
        assert_eq!(inbox.messages[0].sender, "unknown");
        assert_eq!(inbox.messages[0].time, None);
        assert_eq!(inbox.messages[0].status, None);
        assert_eq!(inbox.messages[0].acked_at, None);
        let stored_conversation = {
            let state = controller.state.lock().await;
            let data = state.data.as_ref().unwrap();
            assert_eq!(data.next_seq, 1);
            data.conversation("42").cloned().unwrap()
        };
        assert_eq!(stored_conversation.failure_count, 0);
        assert!(stored_conversation.snapshot.is_empty());
        assert_eq!(stored_conversation.seller_id, None);
        assert_eq!(stored_conversation.seed_after_me_text, None);
    }

    #[tokio::test]
    async fn invalid_item_ids_and_ack_selectors_report_ts_compatible_errors() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("100", vec![]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));

        let error = controller.watch("not-an-id").await.unwrap_err();
        assert_eq!(error.code, codes::INVALID_ITEM_ID);
        assert_eq!(
            error.message,
            "idOrUrl is not a Xianyu item id or url: not-an-id"
        );
        let error = controller.unwatch("").await.unwrap_err();
        assert_eq!(error.code, codes::INVALID_ITEM_ID);
        assert_eq!(error.message, "idOrUrl is not a Xianyu item id or url: ");
        let error = controller
            .read_inbox(ReadInboxInput {
                id_or_url: Some("??".to_string()),
                limit: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::INVALID_ITEM_ID);

        let error = controller
            .ack_messages(AckMessagesInput {
                ids: Some(vec!["   ".to_string(), "".to_string()]),
                id_or_url: None,
            })
            .await
            .unwrap_err();
        assert_eq!(error.code, codes::INVALID_ACK);
        assert_eq!(
            error.message,
            "ack requires message ids or an idOrUrl conversation selector"
        );
    }

    #[tokio::test]
    async fn ack_trims_and_deduplicates_ids() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("100", vec![message("seller", "基线", "09:00")]));
        let controller = InboxController::new(test_options(&store_path, chat_reader(&shared)));
        controller.watch("100").await.unwrap();
        shared.set(make_chat(
            "100",
            vec![
                message("seller", "基线", "09:00"),
                message("seller", "回复", "10:00"),
            ],
        ));
        controller.poll_once().await.unwrap();
        let inbox = controller
            .read_inbox(ReadInboxInput::default())
            .await
            .unwrap();
        let message_id = inbox.messages[0].id.clone();
        let result = controller
            .ack_messages(AckMessagesInput {
                ids: Some(vec![
                    format!("  {message_id}  "),
                    message_id.clone(),
                    "".to_string(),
                    "   ".to_string(),
                ]),
                id_or_url: None,
            })
            .await
            .unwrap();
        assert_eq!(result.acked, 1);
        assert_eq!(result.acked_ids, vec![message_id]);
        assert_eq!(result.pending_count, 0);
    }

    #[tokio::test]
    async fn background_watcher_polls_on_start_wakes_waiters_and_stop_wakes_them() {
        let (_temp, store_path) = temp_store();
        let shared = SharedChat::new(make_chat("1200", vec![message("seller", "基线", "09:00")]));
        let calls = Arc::new(AtomicU64::new(0));
        let read: ReadChatFn = {
            let shared = Arc::clone(&shared);
            let calls = Arc::clone(&calls);
            Arc::new(
                move |_item_id: String,
                      _conversation_id: Option<String>|
                      -> BoxFuture<'static, XResult<ItemChatResult>> {
                    calls.fetch_add(1, Ordering::SeqCst);
                    boxed_chat(shared.get())
                },
            )
        };
        let mut options = test_options(&store_path, read);
        options.poll_interval_ms = 20;
        let controller = InboxController::new(options);
        controller.ensure_watched("1200", None).await.unwrap();
        controller.start().await;
        controller.start().await;

        let status = controller.status().await.unwrap();
        assert!(status.watcher.running);
        assert_eq!(status.watcher.interval_ms, 20);
        assert_eq!(status.watcher.max_watched, 10);

        wait_until(|| {
            let controller = Arc::clone(&controller);
            async move {
                controller
                    .status()
                    .await
                    .unwrap()
                    .conversations
                    .first()
                    .map(|conversation| conversation.seeded)
                    .unwrap_or(false)
            }
        })
        .await;
        assert!(calls.load(Ordering::SeqCst) >= 1);

        shared.set(make_chat(
            "1200",
            vec![
                message("seller", "基线", "09:00"),
                message("seller", "后台新回复", "10:00"),
            ],
        ));
        let waiter = {
            let controller = Arc::clone(&controller);
            tokio::spawn(async move {
                controller
                    .wait_for_messages(WaitForMessagesInput {
                        id_or_url: None,
                        limit: None,
                        timeout_ms: 3000,
                    })
                    .await
            })
        };
        let result = waiter.await.unwrap().unwrap();
        assert_eq!(result.status, "messages");
        assert_eq!(result.messages[0].text, "后台新回复");
        controller
            .ack_messages(AckMessagesInput {
                ids: Some(vec![result.messages[0].id.clone()]),
                id_or_url: None,
            })
            .await
            .unwrap();

        let stopped_waiter = {
            let controller = Arc::clone(&controller);
            tokio::spawn(async move {
                controller
                    .wait_for_messages(WaitForMessagesInput {
                        id_or_url: None,
                        limit: None,
                        timeout_ms: 5000,
                    })
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        controller.stop().await;
        let stopped = tokio::time::timeout(Duration::from_millis(500), stopped_waiter)
            .await
            .expect("waiter should be woken by stop")
            .unwrap()
            .unwrap();
        assert_eq!(stopped.status, "timeout");
        assert_eq!(stopped.pending_count, 0);
        assert!(!controller.status().await.unwrap().watcher.running);
    }

    #[tokio::test]
    async fn read_inbox_and_wait_for_messages_clamp_limits_filter_conversations_and_report_full_pending_count(
    ) {
        let (_temp, store_path) = temp_store();
        let chats: Arc<StdMutex<HashMap<String, ItemChatResult>>> =
            Arc::new(StdMutex::new(HashMap::new()));
        {
            let mut chats = chats.lock().unwrap();
            chats.insert(
                "200".to_string(),
                make_chat("200", vec![message("seller", "基线", "09:00")]),
            );
            chats.insert(
                "201".to_string(),
                make_chat("201", vec![message("seller", "基线", "09:00")]),
            );
        }
        let read: ReadChatFn = {
            let chats = Arc::clone(&chats);
            Arc::new(move |item_id: String, _conversation_id: Option<String>| {
                let chat = chats
                    .lock()
                    .unwrap()
                    .get(&item_id)
                    .cloned()
                    .unwrap_or_else(|| make_chat(&item_id, vec![]));
                boxed_chat(chat)
            })
        };
        let controller = InboxController::new(test_options(&store_path, read));
        controller.watch("200").await.unwrap();
        controller.watch("201").await.unwrap();
        {
            let mut chats = chats.lock().unwrap();
            chats.insert(
                "200".to_string(),
                make_chat(
                    "200",
                    vec![
                        message("seller", "基线", "09:00"),
                        message("seller", "a1", "10:00"),
                        message("seller", "a2", "10:01"),
                    ],
                ),
            );
            chats.insert(
                "201".to_string(),
                make_chat(
                    "201",
                    vec![
                        message("seller", "基线", "09:00"),
                        message("seller", "b1", "10:00"),
                    ],
                ),
            );
        }
        controller.poll_once().await.unwrap();

        let filtered = controller
            .read_inbox(ReadInboxInput {
                id_or_url: Some("https://www.goofish.com/item?id=200".to_string()),
                limit: Some(1),
            })
            .await
            .unwrap();
        assert_eq!(texts(&filtered.messages), vec!["a1"]);
        assert_eq!(filtered.pending_count, 2);

        let all = controller
            .read_inbox(ReadInboxInput {
                id_or_url: None,
                limit: None,
            })
            .await
            .unwrap();
        assert_eq!(texts(&all.messages), vec!["a1", "a2", "b1"]);
        assert_eq!(all.pending_count, 3);

        let clamped_low = controller
            .read_inbox(ReadInboxInput {
                id_or_url: None,
                limit: Some(0),
            })
            .await
            .unwrap();
        assert_eq!(texts(&clamped_low.messages), vec!["a1"]);
        assert_eq!(clamped_low.pending_count, 3);

        let clamped_high = controller
            .read_inbox(ReadInboxInput {
                id_or_url: None,
                limit: Some(500),
            })
            .await
            .unwrap();
        assert_eq!(clamped_high.messages.len(), 3);
        assert_eq!(clamped_high.pending_count, 3);

        let waited = controller
            .wait_for_messages(WaitForMessagesInput {
                id_or_url: Some("201".to_string()),
                limit: Some(1),
                timeout_ms: 500,
            })
            .await
            .unwrap();
        assert_eq!(waited.status, "messages");
        assert_eq!(texts(&waited.messages), vec!["b1"]);
        assert_eq!(waited.pending_count, 1);

        let waited_all = controller
            .wait_for_messages(WaitForMessagesInput {
                id_or_url: None,
                limit: None,
                timeout_ms: 500,
            })
            .await
            .unwrap();
        assert_eq!(waited_all.status, "messages");
        assert_eq!(texts(&waited_all.messages), vec!["a1", "a2", "b1"]);
        assert_eq!(waited_all.pending_count, 3);
    }
}

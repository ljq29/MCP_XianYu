use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub sender: String,
    pub text: String,
    pub time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemChatResult {
    pub item_id: String,
    pub seller_id: Option<String>,
    pub seller_name: Option<String>,
    pub conversation_id: Option<String>,
    pub url: String,
    pub messages: Vec<ChatMessage>,
    pub fetched_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendServerAck {
    pub method: String,
    pub url: String,
    pub http_status: Option<i64>,
    pub ok: Option<bool>,
    pub message_id: Option<String>,
    pub response_snippet: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendReceipt {
    pub basis: String,
    pub input_cleared: bool,
    pub message_appeared: bool,
    pub delivery_status: Option<String>,
    pub message_id: Option<String>,
    pub server_ack: Option<SendServerAck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendChatMessageResult {
    pub item_id: String,
    pub seller_id: Option<String>,
    pub seller_name: Option<String>,
    pub conversation_id: Option<String>,
    pub sent: bool,
    pub message: String,
    pub sent_at: String,
    pub receipt: SendReceipt,
}

const CONVERSATION_PARAMS: [&str; 3] = ["conversationId", "cid", "chatId"];
const SENDER_FIELDS: [&str; 10] = [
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
const TEXT_FIELDS: [&str; 3] = ["text", "content", "message"];
const TIME_FIELDS: [&str; 5] = ["time", "timeText", "timestamp", "createdAt", "date"];
const STATUS_FIELDS: [&str; 3] = ["status", "deliveryStatus", "readStatus"];
const MAX_CHAT_LIMIT: i64 = 200;
const DEFAULT_PAGE_LABEL: &str = "p2";

static SEND_ACK_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|[/_.?&-])(?:send|sendmsg|sendmessage|send_message|send_msg|send-msg|send-message)(?:[/_.?&-]|$)",
    )
    .expect("send ack url regex is valid")
});

static PAGE_LABEL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[A-Za-z][A-Za-z0-9_-]{0,31}\z").expect("page label regex is valid")
});

fn is_js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

fn as_object(value: &Value) -> Option<&Map<String, Value>> {
    match value {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn clean_message_text(value: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in value.chars() {
        if matches!(ch, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}') {
            continue;
        }
        if is_js_whitespace(ch) {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

fn js_number_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    if value.fract() == 0.0 && value.abs() < 1e21 {
        return format!("{:.0}", value);
    }
    let abs = value.abs();
    if !(1e-6..1e21).contains(&abs) {
        let raw = format!("{:e}", value);
        if let Some(pos) = raw.find('e') {
            let (mantissa, exponent) = raw.split_at(pos);
            let exponent = &exponent[1..];
            if exponent.starts_with('-') {
                return format!("{}e{}", mantissa, exponent);
            }
            return format!("{}e+{}", mantissa, exponent);
        }
        return raw;
    }
    value.to_string()
}

fn js_number_to_string(number: &serde_json::Number) -> String {
    if let Some(value) = number.as_i64() {
        return value.to_string();
    }
    if let Some(value) = number.as_u64() {
        return value.to_string();
    }
    match number.as_f64() {
        Some(value) => js_number_string(value),
        None => "NaN".to_string(),
    }
}

fn normalize_text_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => crate::xianyu::search::normalize_text(text),
        _ => String::new(),
    }
}

fn normalize_seller_id(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Number(number)) => Some(js_number_to_string(number)),
        Some(Value::String(text)) => {
            let trimmed = js_trim(text);
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        _ => None,
    }
}

fn normalize_conversation_id(value: Option<&Value>) -> Option<String> {
    normalize_seller_id(value)
}

fn normalize_chat_url(value: Option<&Value>) -> String {
    let Some(Value::String(raw)) = value else {
        return String::new();
    };
    let trimmed = js_trim(raw);
    if trimmed.is_empty() {
        return String::new();
    }
    match Url::parse(trimmed) {
        Ok(parsed) if parsed.scheme() == "http" || parsed.scheme() == "https" => {
            parsed.as_str().to_string()
        }
        _ => String::new(),
    }
}

fn decode_uri_component(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return None;
            }
            let high = (bytes[index + 1] as char).to_digit(16)?;
            let low = (bytes[index + 2] as char).to_digit(16)?;
            out.push((high * 16 + low) as u8);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn conversation_id_from_url(url: &str) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    if let Ok(parsed) = Url::parse(url) {
        for name in CONVERSATION_PARAMS {
            if let Some((_, value)) = parsed.query_pairs().find(|(key, _)| key == name) {
                let trimmed = js_trim(&value);
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    for name in CONVERSATION_PARAMS {
        let pattern = format!("[?&#]{}=([^&#]+)", regex::escape(name));
        if let Ok(regex) = Regex::new(&pattern) {
            if let Some(captures) = regex.captures(url) {
                if let Some(matched) = captures.get(1) {
                    let raw = matched.as_str();
                    return Some(match decode_uri_component(raw) {
                        Some(decoded) => decoded,
                        None => raw.to_string(),
                    });
                }
            }
        }
    }
    None
}

fn sender_from_hint(value: Option<&Value>) -> Option<&'static str> {
    match value {
        Some(Value::Bool(true)) => Some("me"),
        Some(Value::Bool(false)) => Some("seller"),
        Some(Value::Number(number)) => {
            let value = number.as_f64()?;
            if value == 1.0 {
                Some("me")
            } else if value == 0.0 {
                Some("seller")
            } else {
                None
            }
        }
        Some(Value::String(text)) => {
            let token = js_trim(text).to_lowercase();
            if token.is_empty() {
                return None;
            }
            match token.as_str() {
                "me" | "self" | "mine" | "own" | "outgoing" | "out" | "sent" | "right" | "true"
                | "1" => Some("me"),
                "seller" | "other" | "them" | "incoming" | "in" | "received" | "left" | "false"
                | "0" | "peer" | "friend" => Some("seller"),
                _ => None,
            }
        }
        _ => None,
    }
}

fn read_sender(record: &Map<String, Value>) -> &'static str {
    for field in SENDER_FIELDS {
        if let Some(sender) = sender_from_hint(record.get(field)) {
            return sender;
        }
    }
    "unknown"
}

fn read_message_text(record: &Map<String, Value>) -> String {
    for field in TEXT_FIELDS {
        if let Some(Value::String(value)) = record.get(field) {
            let text = clean_message_text(value);
            if !text.is_empty() {
                return text;
            }
        }
    }
    String::new()
}

fn read_message_time(record: &Map<String, Value>) -> Option<String> {
    for field in TIME_FIELDS {
        if let Some(Value::String(value)) = record.get(field) {
            let time = crate::xianyu::search::normalize_text(value);
            if !time.is_empty() {
                return Some(time);
            }
        }
    }
    None
}

fn normalize_message_status(value: Option<&Value>) -> Option<String> {
    let Some(Value::String(text)) = value else {
        return None;
    };
    let token = js_trim(text).to_lowercase();
    if token.is_empty() {
        return None;
    }
    match token.as_str() {
        "read" | "已读" => Some("read".to_string()),
        "delivered" | "已送达" | "送达" => Some("delivered".to_string()),
        "unread" | "未读" => Some("unread".to_string()),
        _ => None,
    }
}

fn read_message_status(record: &Map<String, Value>) -> Option<String> {
    for field in STATUS_FIELDS {
        if let Some(status) = normalize_message_status(record.get(field)) {
            return Some(status);
        }
    }
    None
}

fn read_message_id(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Number(number)) => Some(js_number_to_string(number)),
        Some(Value::String(text)) => {
            let trimmed = crate::xianyu::search::normalize_text(text);
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        }
        _ => None,
    }
}

fn read_record_message_id(record: &Map<String, Value>) -> Option<String> {
    for field in ["messageId", "message_id", "msgId"] {
        if let Some(id) = read_message_id(record.get(field)) {
            return Some(id);
        }
    }
    None
}

fn truncate_utf16(value: &str, max_units: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in value.chars() {
        let width = ch.len_utf16();
        if units + width > max_units {
            break;
        }
        out.push(ch);
        units += width;
    }
    out
}

pub fn parse_chat_data(
    requested_id: &str,
    data: &Value,
    fetched_at: &str,
) -> Result<ItemChatResult, String> {
    let empty = Map::new();
    let source = as_object(data).unwrap_or(&empty);
    let seller_id = normalize_seller_id(source.get("sellerId"));
    let seller_name = {
        let value = normalize_text_value(source.get("sellerName"));
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    };
    let url = normalize_chat_url(source.get("url"));
    let mut messages: Vec<ChatMessage> = Vec::new();

    let raw_messages: &[Value] = match source.get("messages") {
        Some(Value::Array(items)) => items.as_slice(),
        _ => &[],
    };
    for raw in raw_messages {
        match raw {
            Value::String(raw_text) => {
                let text = clean_message_text(raw_text);
                if !text.is_empty() {
                    messages.push(ChatMessage {
                        sender: "unknown".to_string(),
                        text,
                        time: None,
                        status: None,
                        message_id: None,
                    });
                }
            }
            Value::Object(record) => {
                let text = read_message_text(record);
                if text.is_empty() {
                    continue;
                }
                let status = read_message_status(record);
                let message_id = read_record_message_id(record);
                messages.push(ChatMessage {
                    sender: read_sender(record).to_string(),
                    text,
                    time: read_message_time(record),
                    status,
                    message_id,
                });
            }
            _ => {}
        }
    }

    let conversation_id = normalize_conversation_id(source.get("conversationId"))
        .or_else(|| conversation_id_from_url(&url))
        .or_else(|| seller_id.clone());

    Ok(ItemChatResult {
        item_id: requested_id.to_string(),
        seller_id,
        seller_name,
        conversation_id,
        url,
        messages,
        fetched_at: fetched_at.to_string(),
    })
}

fn parse_server_ack(value: Option<&Value>) -> Option<SendServerAck> {
    let record = as_object(value?)?;
    let url = match record.get("url") {
        Some(Value::String(text)) => truncate_utf16(js_trim(text), 500),
        _ => String::new(),
    };
    if url.is_empty() || !SEND_ACK_URL_RE.is_match(&url) {
        return None;
    }
    let method = match record.get("method") {
        Some(Value::String(text)) if !js_trim(text).is_empty() => js_trim(text).to_uppercase(),
        _ => "POST".to_string(),
    };
    if !matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
        return None;
    }
    let http_status = match record.get("httpStatus") {
        Some(Value::Number(number)) => {
            let value = number.as_f64()?;
            if !value.is_finite() {
                return None;
            }
            let truncated = value.trunc();
            if truncated < i64::MIN as f64 || truncated > i64::MAX as f64 {
                return None;
            }
            Some(truncated as i64)
        }
        _ => None,
    };
    let http_status = http_status?;
    if !(200..300).contains(&http_status) {
        return None;
    }
    if matches!(record.get("ok"), Some(Value::Bool(false))) {
        return None;
    }
    let ok = match record.get("ok") {
        Some(Value::Bool(value)) => Some(*value),
        _ => None,
    };
    let message_id = read_message_id(record.get("messageId"));
    let response_snippet = match record.get("responseSnippet") {
        Some(Value::String(text)) if !js_trim(text).is_empty() => Some(truncate_utf16(text, 1000)),
        _ => None,
    };
    Some(SendServerAck {
        method,
        url,
        http_status: Some(http_status),
        ok,
        message_id,
        response_snippet,
    })
}

pub fn parse_sent_message(
    requested_id: &str,
    data: &Value,
    message: &str,
    sent_at: &str,
) -> Result<SendChatMessageResult, String> {
    if js_trim(message).is_empty() {
        return Err("sent message must be a non-empty string".to_string());
    }
    let empty = Map::new();
    let source = as_object(data).unwrap_or(&empty);
    if !matches!(source.get("sent"), Some(Value::Bool(true))) {
        return Err("sent message was not confirmed as sent".to_string());
    }
    let input_cleared = matches!(source.get("inputCleared"), Some(Value::Bool(true)));
    let message_appeared = matches!(source.get("messageAppeared"), Some(Value::Bool(true)));
    if !input_cleared || !message_appeared {
        return Err(
            "sent message confirmation requires inputCleared and messageAppeared to both be true"
                .to_string(),
        );
    }
    let seller_id = normalize_seller_id(source.get("sellerId"));
    let url = normalize_chat_url(source.get("url"));
    let server_ack = parse_server_ack(source.get("serverAck"));
    let raw_delivery_status = normalize_message_status(source.get("deliveryStatus"));
    let delivery_status = raw_delivery_status.or_else(|| {
        if matches!(source.get("deliveryStatus"), Some(Value::String(value)) if value == "sent")
            || message_appeared
        {
            Some("sent".to_string())
        } else {
            None
        }
    });
    let message_id = read_message_id(source.get("messageId"))
        .or_else(|| server_ack.as_ref().and_then(|ack| ack.message_id.clone()));
    let seller_name = {
        let value = normalize_text_value(source.get("sellerName"));
        if value.is_empty() {
            None
        } else {
            Some(value)
        }
    };
    let conversation_id = normalize_conversation_id(source.get("conversationId"))
        .or_else(|| conversation_id_from_url(&url))
        .or_else(|| seller_id.clone());
    let basis = if server_ack.is_none() {
        "dom"
    } else {
        "dom+server"
    };

    Ok(SendChatMessageResult {
        item_id: requested_id.to_string(),
        seller_id,
        seller_name,
        conversation_id,
        sent: true,
        message: message.to_string(),
        sent_at: sent_at.to_string(),
        receipt: SendReceipt {
            basis: basis.to_string(),
            input_cleared,
            message_appeared,
            delivery_status,
            message_id,
            server_ack,
        },
    })
}

fn require_item_id(id: &str) -> Result<String, String> {
    let value = js_trim(id);
    if value.is_empty() {
        Err("item id must be a non-empty string".to_string())
    } else {
        Ok(value.to_string())
    }
}

fn require_message(text: &str) -> Result<String, String> {
    if js_trim(text).is_empty() {
        Err("chat message must be a non-empty string".to_string())
    } else {
        Ok(text.to_string())
    }
}

fn normalize_limit(limit: i64) -> i64 {
    limit.clamp(1, MAX_CHAT_LIMIT)
}

#[derive(Debug, Clone, Default)]
pub struct ChatScriptOptions {
    pub page_label: Option<String>,
    pub conversation_id: Option<String>,
}

fn normalize_page_label(value: Option<&str>) -> Result<String, String> {
    match value {
        None => Ok(DEFAULT_PAGE_LABEL.to_string()),
        Some(value) if PAGE_LABEL_RE.is_match(value) => Ok(value.to_string()),
        Some(_) => Err("chat pageLabel must be a short safe identifier".to_string()),
    }
}

fn normalize_conversation_option(value: Option<&str>) -> Result<Option<String>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let trimmed = js_trim(value);
    if trimmed.is_empty()
        || trimmed.encode_utf16().count() > 256
        || trimmed
            .chars()
            .any(|ch| ch == '\r' || ch == '\n' || ch == '\0')
    {
        return Err("conversationId must be a non-empty safe string".to_string());
    }
    Ok(Some(trimmed.to_string()))
}

const PREAMBLE_TEMPLATE: &str = r##"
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
"##;
const READ_BODY: &str = r##"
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
"##;
const SEND_BODY: &str = r##"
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
"##;

fn build_preamble(
    id: &str,
    limit: i64,
    text: Option<&str>,
    page_label: &str,
    conversation_id: Option<&str>,
) -> String {
    let mut script_input = Map::new();
    script_input.insert("id".to_string(), Value::String(id.to_string()));
    script_input.insert("limit".to_string(), Value::from(limit));
    if let Some(text) = text {
        script_input.insert("text".to_string(), Value::String(text.to_string()));
    }
    if let Some(conversation_id) = conversation_id {
        script_input.insert(
            "conversationId".to_string(),
            Value::String(conversation_id.to_string()),
        );
    }
    let input_json =
        serde_json::to_string(&Value::Object(script_input)).expect("script input serializes");
    let quoted_label = serde_json::to_string(page_label).expect("page label serializes");
    PREAMBLE_TEMPLATE
        .replace("${JSON.stringify(scriptInput)}", &input_json)
        .replacen("__CHAT_PAGE_LABEL__", &quoted_label, 1)
}

pub fn build_chat_read_script(
    id: &str,
    limit: i64,
    options: &ChatScriptOptions,
) -> Result<String, String> {
    let item_id = require_item_id(id)?;
    let safe_limit = normalize_limit(limit);
    let page_label = normalize_page_label(options.page_label.as_deref())?;
    let conversation_id = normalize_conversation_option(options.conversation_id.as_deref())?;
    let mut script = build_preamble(
        &item_id,
        safe_limit,
        None,
        &page_label,
        conversation_id.as_deref(),
    );
    script.push_str(READ_BODY);
    Ok(script)
}

pub fn build_chat_send_script(
    id: &str,
    text: &str,
    options: &ChatScriptOptions,
) -> Result<String, String> {
    let item_id = require_item_id(id)?;
    let message = require_message(text)?;
    let page_label = normalize_page_label(options.page_label.as_deref())?;
    let conversation_id = normalize_conversation_option(options.conversation_id.as_deref())?;
    let mut script = build_preamble(
        &item_id,
        5,
        Some(&message),
        &page_label,
        conversation_id.as_deref(),
    );
    script.push_str(SEND_BODY);
    Ok(script)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FETCHED_AT: &str = "2026-12-13T00:00:00.000Z";
    const SENT_AT: &str = "2026-12-13T00:00:01.000Z";

    fn message(
        sender: &str,
        text: &str,
        time: Option<&str>,
        status: Option<&str>,
        message_id: Option<&str>,
    ) -> ChatMessage {
        ChatMessage {
            sender: sender.to_string(),
            text: text.to_string(),
            time: time.map(str::to_string),
            status: status.map(str::to_string),
            message_id: message_id.map(str::to_string),
        }
    }

    #[test]
    fn parse_chat_data_cleans_messages_directions_times_and_conversation_data() {
        let data = json!({
            "sellerId": 2200123456_u64,
            "sellerName": "  闲鱼卖家  ",
            "conversationId": "conv-42",
            "url": "https://www.goofish.com/im?conversationId=conv-42&itemId=1100",
            "messages": [
                {"text": "  你好\n 在吗？ ", "sender": "self", "time": "10:01"},
                {"content": "在的，可以小刀", "direction": "incoming", "time": "10:02"},
                {"message": "   ", "sender": "me"},
                "  系统提示：对方已读  ",
                {"text": "这个还在吗", "isSelf": 0, "timestamp": 1699999999_u64}
            ]
        });

        let result = parse_chat_data("1100", &data, FETCHED_AT).unwrap();

        assert_eq!(result.item_id, "1100");
        assert_eq!(result.seller_id.as_deref(), Some("2200123456"));
        assert_eq!(result.seller_name.as_deref(), Some("闲鱼卖家"));
        assert_eq!(result.conversation_id.as_deref(), Some("conv-42"));
        assert_eq!(
            result.url,
            "https://www.goofish.com/im?conversationId=conv-42&itemId=1100"
        );
        assert_eq!(result.fetched_at, FETCHED_AT);
        assert_eq!(
            result.messages,
            vec![
                message("me", "你好 在吗？", Some("10:01"), None, None),
                message("seller", "在的，可以小刀", Some("10:02"), None, None),
                message("unknown", "系统提示：对方已读", None, None, None),
                message("seller", "这个还在吗", None, None, None),
            ]
        );
    }

    #[test]
    fn parse_chat_data_falls_back_from_url_and_seller_id_for_the_conversation_id() {
        let from_url = parse_chat_data(
            "2",
            &json!({
                "sellerId": "9001",
                "url": "https://www.goofish.com/im?cid=cid-77&itemId=2",
                "messages": [],
            }),
            FETCHED_AT,
        )
        .unwrap();
        assert_eq!(from_url.conversation_id.as_deref(), Some("cid-77"));
        assert_eq!(from_url.seller_name, None);

        let from_hash = parse_chat_data(
            "3",
            &json!({"url": "https://www.goofish.com/im#/chat?chatId=hash-5", "messages": []}),
            FETCHED_AT,
        )
        .unwrap();
        assert_eq!(from_hash.conversation_id.as_deref(), Some("hash-5"));

        let from_seller = parse_chat_data(
            "4",
            &json!({"sellerId": "seller-8", "url": "https://www.goofish.com/im?itemId=4", "messages": []}),
            FETCHED_AT,
        )
        .unwrap();
        assert_eq!(from_seller.conversation_id.as_deref(), Some("seller-8"));
    }

    #[test]
    fn parse_chat_data_rejects_non_http_urls_and_tolerates_missing_fields() {
        let result = parse_chat_data(
            "5",
            &json!({"url": "javascript:alert(1)", "messages": null}),
            FETCHED_AT,
        )
        .unwrap();

        assert_eq!(result.url, "");
        assert_eq!(result.seller_id, None);
        assert_eq!(result.seller_name, None);
        assert_eq!(result.conversation_id, None);
        assert!(result.messages.is_empty());

        let empty = parse_chat_data("6", &json!({}), FETCHED_AT).unwrap();
        assert_eq!(
            serde_json::to_value(&empty).unwrap(),
            json!({
                "itemId": "6",
                "sellerId": null,
                "sellerName": null,
                "conversationId": null,
                "url": "",
                "messages": [],
                "fetchedAt": FETCHED_AT,
            })
        );
    }

    #[test]
    fn parse_chat_data_maps_every_supported_sender_hint_and_keeps_unknown_when_absent() {
        let data = json!({
            "messages": [
                {"text": "a", "sender": "OUTGOING"},
                {"text": "b", "sender": "other"},
                {"text": "c"},
                {"text": "d", "self": true},
                {"text": "e", "self": false},
                {"text": "f", "direction": 1},
                {"text": "g", "direction": 0},
                {"text": "h", "from": "seller"},
                {"text": "i", "role": "moderator"},
                {"text": "j", "isMine": true, "timeText": "昨天"}
            ]
        });

        let result = parse_chat_data("7", &data, FETCHED_AT).unwrap();

        assert_eq!(
            result
                .messages
                .iter()
                .map(|message| message.sender.as_str())
                .collect::<Vec<_>>(),
            vec![
                "me", "seller", "unknown", "me", "seller", "me", "seller", "seller", "unknown",
                "me"
            ]
        );
        assert_eq!(result.messages[9].time.as_deref(), Some("昨天"));
        assert_eq!(result.messages[0].time, None);
    }

    #[test]
    fn parse_chat_data_skips_malformed_entries_and_preserves_repeated_text() {
        let data = json!({
            "messages": [
                null,
                {"text": 42},
                {"text": "好的"},
                {"text": "好的"},
                "   ",
                null
            ]
        });

        let result = parse_chat_data("8", &data, FETCHED_AT).unwrap();

        assert_eq!(
            result.messages,
            vec![
                message("unknown", "好的", None, None, None),
                message("unknown", "好的", None, None, None),
            ]
        );
    }

    #[test]
    fn parse_sent_message_echoes_the_original_message_and_derives_conversation_data() {
        let result = parse_sent_message(
            "55",
            &json!({
                "sellerId": "9",
                "sellerName": " 卖家 ",
                "url": "https://www.goofish.com/im?conversationId=c9&itemId=55",
                "messages": [],
                "sent": true,
                "inputCleared": true,
                "messageAppeared": true,
            }),
            "  你好，还在吗？ ",
            SENT_AT,
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({
                "itemId": "55",
                "sellerId": "9",
                "sellerName": "卖家",
                "conversationId": "c9",
                "sent": true,
                "message": "  你好，还在吗？ ",
                "sentAt": SENT_AT,
                "receipt": {
                    "basis": "dom",
                    "inputCleared": true,
                    "messageAppeared": true,
                    "deliveryStatus": "sent",
                    "messageId": null,
                    "serverAck": null,
                },
            })
        );
    }

    #[test]
    fn parse_chat_data_extracts_message_status_and_message_id_when_present() {
        let result = parse_chat_data(
            "57",
            &json!({
                "messages": [
                    {"text": "在的", "sender": "seller", "time": "10:02", "status": "已读", "messageId": "m-1"},
                    {"text": "好的", "sender": "me", "deliveryStatus": "delivered"},
                    {"text": "嗯", "sender": "seller", "status": "bogus"},
                ]
            }),
            FETCHED_AT,
        )
        .unwrap();

        assert_eq!(
            result.messages,
            vec![
                message("seller", "在的", Some("10:02"), Some("read"), Some("m-1")),
                message("me", "好的", None, Some("delivered"), None),
                message("seller", "嗯", None, None, None),
            ]
        );
    }

    #[test]
    fn parse_sent_message_reports_dom_delivery_status_message_id_and_server_ack() {
        let result = parse_sent_message(
            "58",
            &json!({
                "sellerId": "9",
                "url": "https://www.goofish.com/im?conversationId=c9",
                "sent": true,
                "inputCleared": true,
                "messageAppeared": true,
                "deliveryStatus": "unread",
                "messageId": "m-9",
                "serverAck": {
                    "method": "post",
                    "url": "/api/message/send",
                    "httpStatus": 200,
                    "ok": true,
                    "messageId": "srv-9",
                    "responseSnippet": "{\"success\":true}",
                },
            }),
            "在吗",
            SENT_AT,
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(&result.receipt).unwrap(),
            json!({
                "basis": "dom+server",
                "inputCleared": true,
                "messageAppeared": true,
                "deliveryStatus": "unread",
                "messageId": "m-9",
                "serverAck": {
                    "method": "POST",
                    "url": "/api/message/send",
                    "httpStatus": 200,
                    "ok": true,
                    "messageId": "srv-9",
                    "responseSnippet": "{\"success\":true}",
                },
            })
        );
    }

    #[test]
    fn parse_sent_message_falls_back_to_the_server_ack_message_id() {
        let result = parse_sent_message(
            "59",
            &json!({
                "sent": true,
                "inputCleared": true,
                "messageAppeared": true,
                "serverAck": {"url": "https://www.goofish.com/api/send", "httpStatus": 200, "ok": true, "messageId": "srv-1"},
            }),
            "你好",
            SENT_AT,
        )
        .unwrap();

        assert_eq!(result.receipt.basis, "dom+server");
        assert_eq!(result.receipt.message_id.as_deref(), Some("srv-1"));
        assert_eq!(result.receipt.delivery_status.as_deref(), Some("sent"));
        let ack = result.receipt.server_ack.as_ref().expect("server ack");
        assert_eq!(ack.method, "POST");
        assert_eq!(ack.http_status, Some(200));
        assert_eq!(ack.ok, Some(true));
        assert_eq!(ack.message_id.as_deref(), Some("srv-1"));
        assert_eq!(ack.response_snippet, None);
    }

    #[test]
    fn parse_sent_message_falls_back_to_the_seller_id_and_rejects_empty_messages() {
        let result = parse_sent_message(
            "56",
            &json!({"sellerId": "123", "sent": true, "inputCleared": true, "messageAppeared": true}),
            "在",
            SENT_AT,
        )
        .unwrap();
        assert_eq!(result.conversation_id.as_deref(), Some("123"));
        assert_eq!(result.seller_name, None);

        let err = parse_sent_message("56", &json!({}), "   ", SENT_AT).unwrap_err();
        assert!(err.contains("non-empty"), "{}", err);
        let err = parse_sent_message("56", &json!({}), "", SENT_AT).unwrap_err();
        assert!(err.contains("non-empty"), "{}", err);
    }

    #[test]
    fn parse_sent_message_requires_explicit_sent_input_cleared_and_message_appeared_confirmations()
    {
        let cases = [
            json!({"inputCleared": true, "messageAppeared": true}),
            json!({"sent": false, "inputCleared": true, "messageAppeared": true}),
            json!({"sent": true, "inputCleared": true}),
            json!({"sent": true, "messageAppeared": true}),
            json!({"sent": true, "inputCleared": true, "messageAppeared": "true"}),
        ];
        for (index, case) in cases.iter().enumerate() {
            let err = parse_sent_message("60", case, "你好", SENT_AT).unwrap_err();
            if index == 0 || index == 1 {
                assert!(err.contains("not confirmed as sent"), "{}", err);
            } else {
                assert!(err.contains("inputCleared and messageAppeared"), "{}", err);
            }
        }
    }

    #[test]
    fn parse_sent_message_ignores_unrelated_failed_or_non_send_server_acks() {
        let base = json!({
            "sent": true,
            "inputCleared": true,
            "messageAppeared": true,
        });
        let with_ack = |ack: Value| {
            let mut data = base.clone();
            data.as_object_mut()
                .unwrap()
                .insert("serverAck".to_string(), ack);
            parse_sent_message("61", &data, "你好", SENT_AT).unwrap()
        };

        let unrelated = with_ack(
            json!({"method": "POST", "url": "/api/track/ping", "httpStatus": 200, "ok": true, "messageId": "x"}),
        );
        assert_eq!(unrelated.receipt.basis, "dom");
        assert!(unrelated.receipt.server_ack.is_none());
        assert_eq!(unrelated.receipt.message_id, None);

        let failed = with_ack(
            json!({"method": "POST", "url": "/api/message/send", "httpStatus": 500, "ok": false, "messageId": "x"}),
        );
        assert_eq!(failed.receipt.basis, "dom");
        assert!(failed.receipt.server_ack.is_none());

        let non_post = with_ack(
            json!({"method": "GET", "url": "/api/message/send", "httpStatus": 200, "ok": true, "messageId": "x"}),
        );
        assert!(non_post.receipt.server_ack.is_none());
        assert_eq!(non_post.receipt.basis, "dom");
    }

    #[test]
    fn build_chat_read_script_opens_p2_clicks_the_chat_entry_and_reads_messages() {
        let script =
            build_chat_read_script("1100375123917", 20, &ChatScriptOptions::default()).unwrap();

        for needle in [
            r#"getPage("p2")"#,
            r#"text="聊一聊""#,
            "https://www.goofish.com/item?id=",
            "item-user-container",
            "conversationId",
            r#"[class*="msg-text-card"]"#,
            r#"[class*="message-item"]"#,
            r"\d{1,2}:\d{2}",
            "slice(-args.limit)",
            "messages: state.messages",
            "已读|未读|已送达|送达",
            "data-message-id",
            r#"status: "blocked""#,
            r#"status: "missing""#,
            r#"const INPUT = {"id":"1100375123917","limit":20};"#,
        ] {
            assert!(script.contains(needle), "script is missing {needle:?}");
        }
        assert!(!script.contains("slice(-limit)"));
        assert!(!script.contains(r#"text="发送""#));
        for forbidden in ["收货地址", "订单", "立即购买", "确认购买"] {
            assert!(
                !script.contains(forbidden),
                "script must not mention {forbidden}"
            );
        }
        assert!(!script.contains("${"));
    }

    #[test]
    fn build_chat_read_script_clamps_the_limit_and_rejects_empty_item_ids() {
        let script = build_chat_read_script("1", 0, &ChatScriptOptions::default()).unwrap();
        assert!(script.contains(r#"const INPUT = {"id":"1","limit":1};"#));

        let script = build_chat_read_script("1", 999, &ChatScriptOptions::default()).unwrap();
        assert!(script.contains(r#"const INPUT = {"id":"1","limit":200};"#));

        let script = build_chat_read_script("1", -5, &ChatScriptOptions::default()).unwrap();
        assert!(script.contains(r#"const INPUT = {"id":"1","limit":1};"#));

        let err = build_chat_read_script("  ", 10, &ChatScriptOptions::default()).unwrap_err();
        assert!(err.contains("item id"), "{}", err);
    }

    #[test]
    fn build_chat_send_script_fills_verifies_sends_and_confirms_the_message() {
        let text = "你好，还在吗？";
        let script =
            build_chat_send_script("1100375123917", text, &ChatScriptOptions::default()).unwrap();

        for needle in [
            r#"getPage("p2")"#,
            r#"text="聊一聊""#,
            r#"text="发 送""#,
            r#"text="发送""#,
            "data-xianyu-chat-input",
            ".fill(CHAT_INPUT, INPUT.text)",
            "did not retain the full message",
            "cleared && appeared",
            "__xianyuNetCapture",
            "appendedSince(baselineMessages, state.messages)",
            r#"status: "unconfirmed""#,
            r#"status: "ok""#,
            "inputCleared: true",
            "messageAppeared: true",
            "serverAck: serverAck",
            "sent: true",
            "message: INPUT.text",
            r#""text":"你好，还在吗？""#,
            r#"const INPUT = {"id":"1100375123917","limit":5,"text":"你好，还在吗？"};"#,
        ] {
            assert!(script.contains(needle), "script is missing {needle:?}");
        }
        for forbidden in ["收货地址", "订单", "立即购买", "确认购买"] {
            assert!(
                !script.contains(forbidden),
                "script must not mention {forbidden}"
            );
        }
        assert!(!script.contains("${"));
    }

    #[test]
    fn build_chat_read_script_supports_safe_page_labels_and_direct_conversation_ids() {
        let default_script =
            build_chat_read_script("42", 10, &ChatScriptOptions::default()).unwrap();
        assert!(default_script.contains(r#"getPage("p2")"#));
        assert!(default_script.contains(r#"const INPUT = {"id":"42","limit":10};"#));
        assert!(!default_script.contains(r#""conversationId":""#));

        let watcher_script = build_chat_read_script(
            "42",
            10,
            &ChatScriptOptions {
                page_label: Some("watcher-chat_1".to_string()),
                conversation_id: Some("conv-abc".to_string()),
            },
        )
        .unwrap();
        assert!(watcher_script.contains(r#"getPage("watcher-chat_1")"#));
        assert!(watcher_script
            .contains(r#"const INPUT = {"id":"42","limit":10,"conversationId":"conv-abc"};"#));
        assert!(watcher_script.contains("https://www.goofish.com/im?conversationId="));
        assert!(watcher_script.contains("encodeURIComponent(CONVERSATION_ID)"));
        assert!(watcher_script.contains("openChatByConversation"));
        assert!(watcher_script.contains("did not open the requested conversation"));

        for bad_label in [
            "",
            "p\"2",
            "p2);alert(1)//",
            "../p2",
            "1p2",
            "p2 p3",
            "p2\n",
        ] {
            let options = ChatScriptOptions {
                page_label: Some(bad_label.to_string()),
                conversation_id: None,
            };
            let err = build_chat_read_script("42", 10, &options).unwrap_err();
            assert!(err.contains("pageLabel"), "label {bad_label:?} gave {err}");
        }

        for bad_conversation in ["  ", "conv\nother", "conv\rx", "conv\0x"] {
            let options = ChatScriptOptions {
                page_label: None,
                conversation_id: Some(bad_conversation.to_string()),
            };
            let err = build_chat_read_script("42", 10, &options).unwrap_err();
            assert!(
                err.contains("conversationId"),
                "conversation {bad_conversation:?} gave {err}"
            );
        }
        let long_options = ChatScriptOptions {
            page_label: None,
            conversation_id: Some("a".repeat(257)),
        };
        let err = build_chat_read_script("42", 10, &long_options).unwrap_err();
        assert!(err.contains("conversationId"), "{}", err);

        let trimmed_options = ChatScriptOptions {
            page_label: None,
            conversation_id: Some("  conv-ok  ".to_string()),
        };
        let script = build_chat_read_script("42", 10, &trimmed_options).unwrap();
        assert!(
            script.contains(r#"const INPUT = {"id":"42","limit":10,"conversationId":"conv-ok"};"#)
        );
    }

    #[test]
    fn build_chat_read_script_verifies_chat_pages_belong_to_the_requested_item() {
        let script =
            build_chat_read_script("1100375123917", 20, &ChatScriptOptions::default()).unwrap();
        for needle in [
            "itemEvidenceFromUrl",
            "pageItemEvidence",
            "verifyPopupPage",
            "belongs to a different item than",
            "could not be verified for item",
            "data-item-id",
            "ITEM_PARAM_NAMES",
            r#"evidence.status === "match""#,
        ] {
            assert!(script.contains(needle), "script is missing {needle:?}");
        }
        assert!(!script.contains("return task.page(popup.label);"));

        let send_script =
            build_chat_send_script("1100375123917", "你好", &ChatScriptOptions::default()).unwrap();
        assert!(send_script.contains("verifyPopupPage"));
        assert!(send_script.contains("belongs to a different item than"));
    }

    #[test]
    fn build_chat_read_script_restricts_evidence_to_goofish_hosts_and_rejects_conflicts() {
        let script =
            build_chat_read_script("1100375123917", 20, &ChatScriptOptions::default()).unwrap();
        assert!(script.contains("function isGoofishHostname"));
        assert!(script.contains(r#"host === "goofish.com""#));
        assert!(script.contains(r#"host.endsWith(".goofish.com")"#));
        assert!(script.contains("function parseGoofishUrl"));
        assert!(script.contains("isGoofishHostname(parsed.hostname)"));
        assert!(script.contains("did not open the requested conversation on goofish.com"));
        assert!(script.contains("conflict = true"));
        assert!(script.contains("!dom.allowed || dom.conflict"));
    }

    #[test]
    fn build_chat_send_script_rejects_empty_text_and_empty_item_ids() {
        for text in ["   ", ""] {
            let err = build_chat_send_script("1", text, &ChatScriptOptions::default()).unwrap_err();
            assert!(err.contains("non-empty"), "{}", err);
        }
        let err = build_chat_send_script("", "你好", &ChatScriptOptions::default()).unwrap_err();
        assert!(err.contains("item id"), "{}", err);
    }

    #[test]
    fn build_chat_send_script_multiset_helpers_and_statuses_are_present() {
        let script = build_chat_send_script("123", "你好", &ChatScriptOptions::default()).unwrap();
        for needle in [
            "messageIdentity",
            "remaining.get(key)",
            r#"entry && entry.sender === "me""#,
        ] {
            assert!(script.contains(needle), "script is missing {needle:?}");
        }
    }

    fn run_chat_script(script: &str, body: &str) -> Value {
        let script_json = serde_json::to_string(script).expect("script serializes");
        let program = format!(
            "const script = {script_json};\n(async () => {{\n{body}\n}})().catch((error) => {{ process.stdout.write(JSON.stringify({{ harnessError: String(error && error.stack ? error.stack : error) }})); }});"
        );
        let mut child = std::process::Command::new("node")
            .arg("-")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("node must be installed to execute chat scripts in tests");
        {
            use std::io::Write as _;
            child
                .stdin
                .as_mut()
                .expect("node stdin")
                .write_all(program.as_bytes())
                .expect("write node program");
        }
        let output = child.wait_with_output().expect("node output");
        if !output.status.success() {
            panic!(
                "node failed with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let stdout = String::from_utf8(output.stdout).expect("node stdout is utf-8");
        let value: Value = serde_json::from_str(&stdout).unwrap_or_else(|error| {
            panic!(
                "node did not return JSON ({error}); stdout={stdout}; stderr={}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        if let Some(error) = value.get("harnessError") {
            panic!("node harness failed: {error}");
        }
        value
    }

    #[test]
    fn build_chat_read_script_rejects_a_popup_chat_page_that_belongs_to_another_item() {
        let script =
            build_chat_read_script("1100375123917", 20, &ChatScriptOptions::default()).unwrap();
        let body = r##"
const itemUrl = "https://www.goofish.com/item?id=1100375123917";
const popupUrl = "https://www.goofish.com/im?itemId=9999999999999";
const itemPage = {
  label: "p2",
  goto: async () => undefined,
  waitForFunction: async () => true,
  url: async () => itemUrl,
  click: async () => ({ popups: [{ label: "popup-1" }] }),
  evaluate: async (fn, arg) => {
    const source = String(fn);
    if (source.includes("item-user-container")) {
      return { sellerId: "seller-1", sellerName: "卖家" };
    }
    if (source.includes("document.title")) {
      return { url: itemUrl, title: "商品", text: "" };
    }
    if (arg === '[class*="item-main-info--"]') {
      return true;
    }
    return false;
  },
};
const popupPage = {
  label: "popup-1",
  url: async () => popupUrl,
  evaluate: async () => false,
  waitForFunction: async () => true,
};
const task = {
  page: () => popupPage,
  pages: async () => [],
  tabs: async () => [],
  adopt: async (page) => page,
};
const run = new Function("getPage", "task", "Date", "return (async () => {\n" + script + "\n})();");
try {
  await run(async () => itemPage, task, Date);
  process.stdout.write(JSON.stringify({ rejected: false }));
} catch (error) {
  process.stdout.write(JSON.stringify({ rejected: true, message: String(error && error.message ? error.message : error) }));
}
"##;
        let output = run_chat_script(&script, body);
        assert_eq!(output["rejected"], json!(true), "{output}");
        let message = output["message"].as_str().unwrap_or("");
        assert!(
            message.contains("belongs to a different item than 1100375123917"),
            "{message}"
        );
    }

    #[test]
    fn build_chat_read_script_reads_a_delisted_item_chat_directly_by_conversation_id() {
        let script = build_chat_read_script(
            "123",
            20,
            &ChatScriptOptions {
                page_label: Some("watcher-chat".to_string()),
                conversation_id: Some("conv-delisted".to_string()),
            },
        )
        .unwrap();
        let body = r##"
const conversationId = "conv-delisted";
const imUrl = "https://www.goofish.com/im?conversationId=" + conversationId;
const labels = [];
const visited = [];
const page = {
  label: "watcher-chat",
  goto: async (url) => {
    visited.push(url);
  },
  url: async () => imUrl,
  evaluate: async (fn, arg) => {
    const source = String(fn);
    if (source.includes("args.candidates")) {
      return {
        url: imUrl,
        title: "聊天",
        blocked: false,
        missing: false,
        input: { kind: "textarea", count: 1, value: "" },
        messages: [{ sender: "seller", text: "还在的", time: "10:02" }],
      };
    }
    if (source.includes("document.title")) {
      return { url: imUrl, title: "聊天", text: "" };
    }
    if (source.includes("document.querySelector")) {
      return true;
    }
    return false;
  },
};
const task = {
  page: () => page,
  pages: async () => [],
  tabs: async () => [],
  adopt: async (candidate) => candidate,
};
const run = new Function("getPage", "task", "Date", "return (async () => {\n" + script + "\n})();");
const getPage = async (label) => {
  labels.push(label);
  return page;
};
const result = await run(getPage, task, Date);
process.stdout.write(JSON.stringify({ labels, visited, result }));
"##;
        let output = run_chat_script(&script, body);
        let im_url = "https://www.goofish.com/im?conversationId=conv-delisted";
        assert_eq!(output["labels"], json!(["watcher-chat"]), "{output}");
        assert_eq!(output["visited"], json!([im_url]), "{output}");
        assert_eq!(output["result"]["status"], "ok", "{output}");
        assert_eq!(output["result"]["requestedId"], "123", "{output}");
        assert_eq!(output["result"]["data"]["conversationId"], "conv-delisted");
        assert_eq!(output["result"]["data"]["url"], im_url);
        assert_eq!(
            output["result"]["data"]["messages"],
            json!([{"sender": "seller", "text": "还在的", "time": "10:02"}])
        );
    }

    #[test]
    fn build_chat_read_script_rejects_popup_pages_with_host_or_evidence_conflicts() {
        let script =
            build_chat_read_script("1100375123917", 20, &ChatScriptOptions::default()).unwrap();
        let body = r##"
const itemUrl = "https://www.goofish.com/item?id=1100375123917";
const makeItemPage = () => ({
  label: "p2",
  goto: async () => undefined,
  waitForFunction: async () => true,
  url: async () => itemUrl,
  click: async () => ({ popups: [{ label: "popup-1" }] }),
  evaluate: async (fn, arg) => {
    const source = String(fn);
    if (source.includes("item-user-container")) {
      return { sellerId: "seller-1", sellerName: "卖家" };
    }
    if (source.includes("document.title")) {
      return { url: itemUrl, title: "商品", text: "" };
    }
    if (arg === '[class*="item-main-info--"]') {
      return true;
    }
    return false;
  },
});
const scenarios = [
  { popupUrl: "https://evil.example/im?itemId=1100375123917", domResult: false },
  { popupUrl: "https://goofish.com.evil.example/im?itemId=1100375123917", domResult: false },
  {
    popupUrl: "https://www.goofish.com/im?itemId=1100375123917&itemId=999999",
    domResult: { allowed: true, match: true, conflict: false },
  },
  {
    popupUrl: "https://www.goofish.com/im?itemId=1100375123917",
    domResult: { allowed: true, match: true, conflict: true },
  },
];
const results = [];
for (const scenario of scenarios) {
  const popupPage = {
    label: "popup-1",
    url: async () => scenario.popupUrl,
    evaluate: async (fn) => {
      const source = String(fn);
      if (source.includes("goofishHost")) {
        return scenario.domResult;
      }
      return false;
    },
    waitForFunction: async () => true,
  };
  const task = {
    page: () => popupPage,
    pages: async () => [],
    tabs: async () => [],
    adopt: async (candidate) => candidate,
  };
  const run = new Function("getPage", "task", "Date", "return (async () => {\n" + script + "\n})();");
  try {
    await run(async () => makeItemPage(), task, Date);
    results.push({ rejected: false });
  } catch (error) {
    results.push({ rejected: true, message: String(error && error.message ? error.message : error) });
  }
}
process.stdout.write(JSON.stringify(results));
"##;
        let output = run_chat_script(&script, body);
        let results = output.as_array().expect("results array");
        assert_eq!(results.len(), 4);
        for result in results {
            assert_eq!(result["rejected"], json!(true), "{result}");
            let message = result["message"].as_str().unwrap_or("");
            assert!(
                message.contains("belongs to a different item than 1100375123917"),
                "{message}"
            );
        }
    }

    #[test]
    fn build_chat_read_script_rejects_a_conversation_redirect_away_from_goofish_com() {
        let script = build_chat_read_script(
            "123",
            20,
            &ChatScriptOptions {
                page_label: None,
                conversation_id: Some("conv-redirect".to_string()),
            },
        )
        .unwrap();
        let body = r##"
const conversationId = "conv-redirect";
let now = 1000000;
const evilUrl = "https://evil.example/im?conversationId=" + conversationId;
const page = {
  label: "p2",
  goto: async () => undefined,
  url: async () => evilUrl,
  evaluate: async (fn) => {
    const source = String(fn);
    if (source.includes("args.candidates")) {
      return {
        url: evilUrl,
        title: "",
        blocked: false,
        missing: false,
        input: { kind: "textarea", count: 1, value: "" },
        messages: [{ sender: "seller", text: "还在的", time: "10:02" }],
      };
    }
    return false;
  },
};
const task = {
  page: () => page,
  pages: async () => [],
  tabs: async () => [],
  adopt: async (candidate) => candidate,
};
const run = new Function("getPage", "task", "Date", "return (async () => {\n" + script + "\n})();");
const fakeDate = {
  now: () => {
    now += 100000;
    return now;
  },
};
try {
  await run(async () => page, task, fakeDate);
  process.stdout.write(JSON.stringify({ rejected: false }));
} catch (error) {
  process.stdout.write(JSON.stringify({ rejected: true, message: String(error && error.message ? error.message : error) }));
}
"##;
        let output = run_chat_script(&script, body);
        assert_eq!(output["rejected"], json!(true), "{output}");
        let message = output["message"].as_str().unwrap_or("");
        assert!(
            message.contains("did not open the requested conversation on goofish.com"),
            "{message}"
        );
    }

    #[test]
    fn build_chat_send_script_multiset_diff_handles_duplicates_message_ids_and_sender_checks() {
        let script = build_chat_send_script("123", "你好", &ChatScriptOptions::default()).unwrap();
        let body = r##"
const itemUrl = "https://www.goofish.com/item?id=123";
const chatUrl = "https://www.goofish.com/im?itemId=123&conversationId=c1";
const runScenario = async (baselineMessages, afterMessages) => {
  let now = 1000000;
  let inputValue = "";
  let readCount = 0;
  const itemPage = {
    label: "p2",
    goto: async () => undefined,
    waitForFunction: async () => true,
    url: async () => itemUrl,
    click: async () => ({ popups: [{ label: "popup-1" }] }),
    evaluate: async (fn, arg) => {
      const source = String(fn);
      if (source.includes("item-user-container")) {
        return { sellerId: "seller-1", sellerName: "卖家" };
      }
      if (source.includes("document.title")) {
        return { url: itemUrl, title: "商品", text: "" };
      }
      if (arg === '[class*="item-main-info--"]') {
        return true;
      }
      return false;
    },
  };
  const chatPage = {
    label: "popup-1",
    url: async () => chatUrl,
    waitForFunction: async () => true,
    fill: async (_selector, value) => {
      inputValue = value;
    },
    click: async () => {
      inputValue = "";
      return {};
    },
    waitForTimeout: async () => {
      now += 25000;
    },
    evaluate: async (fn, arg) => {
      const source = String(fn);
      if (source.includes("goofishHost")) {
        return { allowed: true, match: true, conflict: false };
      }
      if (source.includes("data-xianyu-chat-input")) {
        return { kind: "textarea", count: 1 };
      }
      if (source.includes("args.candidates")) {
        readCount += 1;
        return {
          url: chatUrl,
          title: "聊天",
          blocked: false,
          missing: false,
          input: { kind: "textarea", count: 1, value: inputValue },
          messages: readCount === 1 ? baselineMessages : afterMessages,
        };
      }
      if (source.includes("__xianyuNetHooked")) {
        return undefined;
      }
      if (source.includes("__xianyuNetCapture")) {
        return [];
      }
      if (arg === '[data-xianyu-chat-input="1"]' || source.includes("document.querySelector(selector)")) {
        return inputValue;
      }
      return undefined;
    },
  };
  const task = {
    page: () => chatPage,
    pages: async () => [],
    tabs: async () => [],
    adopt: async (candidate) => candidate,
  };
  const run = new Function("getPage", "task", "Date", "return (async () => {\n" + script + "\n})();");
  const fakeDate = { now: () => now };
  return await run(async () => itemPage, task, fakeDate);
};
const repeatedSameText = await runScenario(
  [{ sender: "me", text: "你好", time: "10:00" }],
  [
    { sender: "me", text: "你好", time: "10:00" },
    { sender: "me", text: "你好", time: "10:01" },
  ],
);
const repeatedWithIds = await runScenario(
  [{ sender: "me", text: "你好", time: "10:00", messageId: "m1" }],
  [
    { sender: "me", text: "你好", time: "10:00", messageId: "m1" },
    { sender: "me", text: "你好", time: "10:01", messageId: "m2" },
  ],
);
const staleSameText = await runScenario(
  [{ sender: "me", text: "你好", time: "10:00" }],
  [{ sender: "me", text: "你好", time: "10:00" }],
);
const sellerSameText = await runScenario(
  [{ sender: "seller", text: "在的", time: "10:00" }],
  [
    { sender: "seller", text: "在的", time: "10:00" },
    { sender: "seller", text: "你好", time: "10:01" },
  ],
);
const disjoint = await runScenario(
  [{ sender: "seller", text: "在的", time: "10:00" }],
  [{ sender: "me", text: "你好", time: "10:01" }],
);
process.stdout.write(JSON.stringify({ repeatedSameText, repeatedWithIds, staleSameText, sellerSameText, disjoint }));
"##;
        let output = run_chat_script(&script, body);
        assert_eq!(output["repeatedSameText"]["status"], "ok", "{output}");
        assert_eq!(
            output["repeatedSameText"]["data"]["inputCleared"],
            json!(true)
        );
        assert_eq!(
            output["repeatedSameText"]["data"]["messageAppeared"],
            json!(true)
        );

        assert_eq!(output["repeatedWithIds"]["status"], "ok", "{output}");
        assert_eq!(output["repeatedWithIds"]["data"]["messageId"], "m2");

        for key in ["staleSameText", "sellerSameText", "disjoint"] {
            assert_eq!(output[key]["status"], "unconfirmed", "{key}: {output}");
            assert!(output[key]["detail"].is_object(), "{key}: {output}");
            assert_eq!(
                output[key]["detail"],
                json!({"inputCleared": true, "messageAppeared": false}),
                "{key}: {output}"
            );
        }
    }

    #[test]
    fn parse_chat_data_matches_whatwg_url_query_decoding_for_conversation_ids() {
        let cases = [
            (
                "https://www.goofish.com/im?conversationId=conv+a%2Bb&x=1",
                Some("conv a+b"),
            ),
            (
                "https://www.goofish.com/im?conversationId=%E4%B8%AD%E6%96%87&messages",
                Some("中文"),
            ),
            (
                "https://www.goofish.com/im?conversationId=&conversationId=second&messages",
                Some("second"),
            ),
            (
                "https://www.goofish.com/im?cid=a%2Bb+c&messages",
                Some("a+b c"),
            ),
            (
                "https://www.goofish.com/im#/chat?conversationId=hash%20value",
                Some("hash value"),
            ),
        ];
        for (url, expected) in cases {
            let result =
                parse_chat_data("1", &json!({"url": url, "messages": []}), FETCHED_AT).unwrap();
            assert_eq!(result.conversation_id.as_deref(), expected, "{url}");
        }
    }

    #[test]
    fn build_chat_send_script_serializes_text_as_compact_json_like_json_stringify() {
        let text = "a\"b\\c\nd\te\u{0001}\u{001f}\u{2028}\u{2029}😀你好/";
        let script = build_chat_send_script("1", text, &ChatScriptOptions::default()).unwrap();
        let input_line = script
            .lines()
            .find(|line| line.starts_with("const INPUT = "))
            .expect("input line");
        assert_eq!(
            input_line,
            "const INPUT = {\"id\":\"1\",\"limit\":5,\"text\":\"a\\\"b\\\\c\\nd\\te\\u0001\\u001f\u{2028}\u{2029}😀你好/\"};"
        );
    }
}

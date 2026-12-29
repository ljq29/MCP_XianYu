use crate::error::XianyuError;
use crate::xianyu::inbox::{
    AckMessagesInput, InboxController, ReadInboxInput, WaitForMessagesInput,
};
use crate::xianyu::types::*;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::{Arc, OnceLock};

pub const SERVER_NAME: &str = "xianyu";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";
pub const SUPPORTED_PROTOCOL_VERSIONS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

pub const SELLER_COMMUNICATION_RULES: &str =
    "Xianyu seller communication rules (MUST follow for every seller message): 1) Never disclose or fabricate the buyer's purpose, identity, or background (for example 自用, 工作, 开发, 跑 AI, 送人, 学生) — never use it as a bargaining reason. 2) Keep messages limited to price and product facts: model, configuration, condition, warranty, accessories, and trade method. Ask directly how much the seller can accept or what the lowest price is. 3) Never ask the seller whether 验货宝 is supported and never add it to the question list; decide inspection-service eligibility from the listing and platform rules yourself.";

pub fn redact_secrets(text: &str) -> String {
    let patterns = [
        (r"(?i)(Bearer\s+)[A-Za-z0-9._~+/=-]{6,}", "${1}***"),
        (r"(?-u:\b)(xy|egb)_[A-Za-z0-9_-]{6,}(?-u:\b)", "${1}_***"),
        (
            r#"(?i)(?-u:\b)(token|authorization|api[_-]?key|secret)(["']?\s*[:=]\s*["']?)[^\s"',;}]{4,}"#,
            "${1}${2}***",
        ),
    ];
    let mut out = text.to_string();
    for (pat, replacement) in patterns {
        let re = Regex::new(pat).unwrap();
        out = re.replace_all(&out, replacement).into_owned();
    }
    out
}

pub fn tool_definitions() -> &'static Vec<Value> {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        serde_json::from_str(include_str!("mcp-tools.json")).expect("valid embedded mcp-tools.json")
    })
}

pub fn success_result(value: &Value) -> Value {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": value,
    })
}

pub fn failure_message_result(message: &str) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": message }],
    })
}

pub fn failure_result(error: &XianyuError) -> Value {
    let trimmed = error.message.trim();
    let message = if trimmed.is_empty() {
        redact_secrets("Unknown error")
    } else {
        redact_secrets(trimmed)
    };
    let mut payload = Map::new();
    payload.insert("code".into(), Value::String(error.code.clone()));
    payload.insert("message".into(), Value::String(message));
    if let Some(details) = &error.details {
        payload.insert("details".into(), Value::Object(details.clone()));
    }
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": Value::Object(payload).to_string() }],
    })
}

pub struct McpServer {
    pub service: Arc<dyn XianyuToolService>,
    pub inbox: Arc<InboxController>,
}

impl McpServer {
    pub fn new(service: Arc<dyn XianyuToolService>, inbox: Arc<InboxController>) -> Arc<Self> {
        Arc::new(Self { service, inbox })
    }

    pub async fn handle_rpc(&self, message: &Value) -> Option<Value> {
        if !message.is_object() {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        }
        let method = match message.get("method").and_then(|m| m.as_str()) {
            Some(m) => m,
            None => return None,
        };
        let id = match message.get("id") {
            Some(v) if !v.is_null() => v.clone(),
            _ => return None,
        };
        match method {
            "initialize" => {
                let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
                let valid_params = params
                    .get("protocolVersion")
                    .map(|v| v.is_string())
                    .unwrap_or(false)
                    && params
                        .get("capabilities")
                        .map(|v| v.is_object())
                        .unwrap_or(false)
                    && params
                        .get("clientInfo")
                        .map(|v| v.is_object())
                        .unwrap_or(false);
                if !valid_params {
                    return Some(rpc_error(id, -32602, "Invalid params"));
                }
                let requested = params
                    .get("protocolVersion")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let version = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
                    requested
                } else {
                    LATEST_PROTOCOL_VERSION
                };
                Some(rpc_result(
                    id,
                    json!({
                        "protocolVersion": version,
                        "capabilities": { "tools": { "listChanged": true } },
                        "serverInfo": { "name": SERVER_NAME, "version": SERVER_VERSION },
                        "instructions": SELLER_COMMUNICATION_RULES,
                    }),
                ))
            }
            "ping" => Some(rpc_result(id, json!({}))),
            "tools/list" => Some(rpc_result(id, json!({ "tools": tool_definitions() }))),
            "tools/call" => {
                let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
                let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
                if name.is_empty() {
                    return Some(rpc_error(
                        id,
                        -32602,
                        "Invalid params: tool name is required",
                    ));
                }
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let result = self.call_tool(name, args).await;
                Some(rpc_result(id, result))
            }
            _ => Some(rpc_error(id, -32601, "Method not found")),
        }
    }

    pub async fn call_tool(&self, name: &str, args: Value) -> Value {
        let known = tool_definitions()
            .iter()
            .any(|t| t.get("name").and_then(|n| n.as_str()) == Some(name));
        if !known {
            return failure_message_result(&format!("MCP error -32602: Tool {name} not found"));
        }
        let obj = match args {
            Value::Object(map) => map,
            Value::Null => Map::new(),
            other => {
                return validation_error(
                    name,
                    &format!("Expected object, received {}", json_type_name(&other)),
                )
            }
        };
        let started = std::time::Instant::now();
        let out = match self.call_tool_inner(name, &obj).await {
            Ok(CallOutput::Plain(value)) => {
                if let Err(msg) = self.validate_output(name, &value) {
                    failure_message_result(&format!(
                        "MCP error -32602: Output validation error: {msg}"
                    ))
                } else {
                    success_result(&value)
                }
            }
            Ok(CallOutput::Ready(result)) => result,
            Err(err_result) => err_result,
        };
        tracing::info!(
            tool = name,
            is_error = out
                .get("isError")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "tool call completed"
        );
        out
    }

    async fn call_tool_inner(
        &self,
        name: &str,
        obj: &Map<String, Value>,
    ) -> Result<CallOutput, Value> {
        match name {
            "xianyu_search" => {
                let keyword =
                    req_trimmed_string(obj, "keyword").map_err(|d| validation_error(name, &d))?;
                let page =
                    opt_int(obj, "page", 1, 1, 50).map_err(|d| validation_error(name, &d))?;
                let limit =
                    opt_int(obj, "limit", 20, 1, 30).map_err(|d| validation_error(name, &d))?;
                let result = self
                    .service
                    .search(SearchInput {
                        keyword,
                        page: Some(page),
                        limit: Some(limit),
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(result).unwrap()))
            }
            "xianyu_get_item" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let result = self
                    .service
                    .get_item(ItemInput { id_or_url: id })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(result).unwrap()))
            }
            "xianyu_get_item_skus" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let result = self
                    .service
                    .get_skus(ItemInput { id_or_url: id })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(result).unwrap()))
            }
            "xianyu_get_item_images" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let indexes = match obj.get("indexes") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(items)) => {
                        if items.is_empty() {
                            return Err(validation_error(
                                name,
                                "Array must contain at least 1 element(s) at indexes",
                            ));
                        }
                        if items.len() > 4 {
                            return Err(validation_error(
                                name,
                                "Array must contain at most 4 element(s) at indexes",
                            ));
                        }
                        let mut out = Vec::with_capacity(items.len());
                        for (i, item) in items.iter().enumerate() {
                            let n = check_int(item, &format!("indexes[{i}]"))
                                .map_err(|d| validation_error(name, &d))?;
                            if n < 1 {
                                return Err(validation_error(
                                    name,
                                    &format!(
                                        "Number must be greater than or equal to 1 at indexes[{i}]"
                                    ),
                                ));
                            }
                            out.push(n);
                        }
                        Some(out)
                    }
                    Some(other) => {
                        return Err(validation_error(
                            name,
                            &format!(
                                "Expected array, received {} at indexes",
                                json_type_name(other)
                            ),
                        ))
                    }
                };
                let r = self
                    .service
                    .get_item_images(ItemImagesInput {
                        id_or_url: id,
                        indexes,
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                let images_meta: Vec<Value> = r
                    .images
                    .iter()
                    .map(|img| {
                        json!({
                            "index": img.index,
                            "url": img.url,
                            "mimeType": img.mime_type,
                            "byteLength": img.byte_length,
                        })
                    })
                    .collect();
                let metadata = json!({
                    "id": r.id,
                    "totalImages": r.total_images,
                    "count": r.count,
                    "images": images_meta,
                });
                self.validate_output(name, &metadata).map_err(|m| {
                    failure_message_result(&format!(
                        "MCP error -32602: Output validation error: {m}"
                    ))
                })?;
                let mut content = vec![json!({
                    "type": "text",
                    "text": serde_json::to_string_pretty(&metadata).unwrap(),
                })];
                for img in &r.images {
                    content.push(json!({
                        "type": "image",
                        "data": img.data,
                        "mimeType": img.mime_type,
                    }));
                }
                Ok(CallOutput::Ready(json!({
                    "content": content,
                    "structuredContent": metadata,
                })))
            }
            "xianyu_get_chat" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let limit =
                    opt_int(obj, "limit", 20, 1, 50).map_err(|d| validation_error(name, &d))?;
                let r = self
                    .service
                    .get_chat(
                        ChatInput {
                            id_or_url: id,
                            limit: Some(limit),
                        },
                        ChatReadOptions::default(),
                    )
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(r).unwrap()))
            }
            "xianyu_send_chat_message" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let text = match obj.get("text") {
                    Some(Value::String(s)) => {
                        let len = s.encode_utf16().count();
                        if len < 1 {
                            return Err(validation_error(
                                name,
                                "String must contain at least 1 character(s) at text",
                            ));
                        }
                        if len > 2000 {
                            return Err(validation_error(
                                name,
                                "String must contain at most 2000 character(s) at text",
                            ));
                        }
                        s.clone()
                    }
                    None | Some(Value::Null) => {
                        return Err(validation_error(name, "Required at text"));
                    }
                    Some(other) => {
                        return Err(validation_error(
                            name,
                            &format!(
                                "Expected string, received {} at text",
                                json_type_name(other)
                            ),
                        ))
                    }
                };
                match obj.get("confirm") {
                    Some(Value::Bool(true)) => {}
                    Some(Value::Bool(false)) => {
                        return Err(validation_error(
                            name,
                            "Invalid literal value, expected true at confirm",
                        ))
                    }
                    _ => return Err(validation_error(name, "Required at confirm")),
                }
                let result = self
                    .service
                    .send_chat_message(SendChatMessageInput {
                        id_or_url: id,
                        text: text.clone(),
                        confirm: true,
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                if let Err(err) = self
                    .inbox
                    .ensure_watched(&result.item_id, Some(&text))
                    .await
                {
                    eprintln!(
                        "[xianyu-mcp] failed to watch conversation after send: {}",
                        redact_secrets(&err.message)
                    );
                }
                Ok(CallOutput::Plain(serde_json::to_value(result).unwrap()))
            }
            "xianyu_watch_chat" => {
                let id =
                    req_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let active = match obj.get("active") {
                    None | Some(Value::Null) => true,
                    Some(Value::Bool(b)) => *b,
                    Some(other) => {
                        return Err(validation_error(
                            name,
                            &format!(
                                "Expected boolean, received {} at active",
                                json_type_name(other)
                            ),
                        ))
                    }
                };
                if active {
                    let conv = self
                        .inbox
                        .watch(&id)
                        .await
                        .map_err(|e| failure_result(&e))?;
                    Ok(CallOutput::Plain(
                        json!({ "active": true, "conversation": conv }),
                    ))
                } else {
                    let r = self
                        .inbox
                        .unwatch(&id)
                        .await
                        .map_err(|e| failure_result(&e))?;
                    Ok(CallOutput::Plain(
                        json!({ "active": false, "itemId": r.item_id, "removed": r.removed }),
                    ))
                }
            }
            "xianyu_wait_for_messages" => {
                let id_or_url =
                    opt_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let timeout_seconds = opt_int(obj, "timeoutSeconds", 30, 1, 120)
                    .map_err(|d| validation_error(name, &d))?;
                let limit =
                    opt_int(obj, "limit", 20, 1, 100).map_err(|d| validation_error(name, &d))?;
                let r = self
                    .inbox
                    .wait_for_messages(WaitForMessagesInput {
                        id_or_url,
                        timeout_ms: (timeout_seconds as u64) * 1000,
                        limit: Some(limit as usize),
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(r).unwrap()))
            }
            "xianyu_read_inbox" => {
                let id_or_url =
                    opt_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let limit =
                    opt_int(obj, "limit", 50, 1, 200).map_err(|d| validation_error(name, &d))?;
                let r = self
                    .inbox
                    .read_inbox(ReadInboxInput {
                        id_or_url,
                        limit: Some(limit as usize),
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(r).unwrap()))
            }
            "xianyu_ack_messages" => {
                let ids = match obj.get("ids") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(items)) => {
                        let mut out = Vec::new();
                        for (i, item) in items.iter().enumerate() {
                            match item {
                                Value::String(s) if !s.trim().is_empty() => {
                                    out.push(s.trim().to_string())
                                }
                                Value::String(_) => {
                                    return Err(validation_error(
                                        name,
                                        &format!(
                                        "String must contain at least 1 character(s) at ids[{i}]"
                                    ),
                                    ))
                                }
                                other => {
                                    return Err(validation_error(
                                        name,
                                        &format!(
                                            "Expected string, received {} at ids[{i}]",
                                            json_type_name(other)
                                        ),
                                    ))
                                }
                            }
                        }
                        Some(out)
                    }
                    Some(other) => {
                        return Err(validation_error(
                            name,
                            &format!("Expected array, received {} at ids", json_type_name(other)),
                        ))
                    }
                };
                let id_or_url =
                    opt_trimmed_string(obj, "idOrUrl").map_err(|d| validation_error(name, &d))?;
                let r = self
                    .inbox
                    .ack_messages(AckMessagesInput { ids, id_or_url })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(r).unwrap()))
            }
            "xianyu_watch_status" => {
                let r = self.inbox.status().await.map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(r).unwrap()))
            }
            "xianyu_get_login_qr" => {
                let include_image = match obj.get("includeImage") {
                    None | Some(Value::Null) => false,
                    Some(Value::Bool(b)) => *b,
                    Some(other) => {
                        return Err(validation_error(
                            name,
                            &format!(
                                "Expected boolean, received {} at includeImage",
                                json_type_name(other)
                            ),
                        ))
                    }
                };
                let out = self
                    .service
                    .get_login_qr(LoginQrInput { include_image })
                    .await
                    .map_err(|e| failure_result(&e))?;
                let metadata = serde_json::to_value(&out.result).unwrap();
                self.validate_output(name, &metadata).map_err(|m| {
                    failure_message_result(&format!(
                        "MCP error -32602: Output validation error: {m}"
                    ))
                })?;
                let mut content = vec![json!({
                    "type": "text",
                    "text": serde_json::to_string_pretty(&metadata).unwrap(),
                })];
                if let Some(png_base64) = out.png_base64 {
                    content.push(json!({
                        "type": "image",
                        "data": png_base64,
                        "mimeType": "image/png",
                    }));
                }
                Ok(CallOutput::Ready(json!({
                    "content": content,
                    "structuredContent": metadata,
                })))
            }
            "xianyu_login_status" => {
                let timeout_seconds = opt_int(obj, "timeoutSeconds", 15, 1, 60)
                    .map_err(|d| validation_error(name, &d))?;
                let result = self
                    .service
                    .get_login_status(LoginStatusInput {
                        timeout_seconds: Some(timeout_seconds),
                    })
                    .await
                    .map_err(|e| failure_result(&e))?;
                Ok(CallOutput::Plain(serde_json::to_value(result).unwrap()))
            }
            _ => Err(failure_message_result(&format!(
                "MCP error -32602: Tool {name} not found"
            ))),
        }
    }

    fn validate_output(&self, name: &str, value: &Value) -> Result<(), String> {
        let tool = tool_definitions()
            .iter()
            .find(|t| t.get("name").and_then(|n| n.as_str()) == Some(name))
            .unwrap();
        let schema = tool.get("outputSchema").unwrap();
        validate_schema(value, schema, "")
    }
}

enum CallOutput {
    Plain(Value),
    Ready(Value),
}

fn validate_schema(value: &Value, schema: &Value, path: &str) -> Result<(), String> {
    let field_path = |key: &str| {
        if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        }
    };
    if let Some(expected_type) = schema.get("type").and_then(|t| t.as_str()) {
        let ok = match expected_type {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "number" => value.is_number(),
            "integer" => value.as_i64().is_some() || value.as_u64().is_some(),
            "boolean" => value.is_boolean(),
            "null" => value.is_null(),
            _ => true,
        };
        if !ok {
            return Err(format!("{path}: expected {expected_type}, got {value}"));
        }
    }
    if let Some(en) = schema.get("enum").and_then(|e| e.as_array()) {
        if !en.contains(value) {
            return Err(format!("{path}: value {value} not in enum"));
        }
    }
    if let Some(min) = schema.get("minimum").and_then(|m| m.as_f64()) {
        if value.as_f64().unwrap_or(f64::NEG_INFINITY) < min {
            return Err(format!("{path}: below minimum {min}"));
        }
    }
    if let Some(max) = schema.get("maximum").and_then(|m| m.as_f64()) {
        if value.as_f64().unwrap_or(f64::INFINITY) > max {
            return Err(format!("{path}: above maximum {max}"));
        }
    }
    if let Value::Object(map) = value {
        if let Some(props) = schema.get("properties").and_then(|p| p.as_object()) {
            if let Some(req) = schema.get("required").and_then(|r| r.as_array()) {
                for key in req.iter().filter_map(|k| k.as_str()) {
                    if !map.contains_key(key) {
                        return Err(format!("missing required field {key} at {path}"));
                    }
                }
            }
            for (k, v) in map {
                if let Some(sub) = props.get(k) {
                    validate_schema(v, sub, &field_path(k))?;
                } else if schema.get("additionalProperties").and_then(|v| v.as_bool())
                    == Some(false)
                {
                    return Err(format!("unexpected additional property {k} at {path}"));
                }
            }
        }
    }
    if let Value::Array(arr) = value {
        if let Some(items) = schema.get("items") {
            for (i, item) in arr.iter().enumerate() {
                validate_schema(item, items, &format!("{path}[{i}]"))?;
            }
        }
    }
    Ok(())
}

fn validation_error(name: &str, detail: &str) -> Value {
    failure_message_result(&format!(
        "MCP error -32602: Input validation error: Invalid arguments for tool {name}: {detail}"
    ))
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn req_trimmed_string(obj: &Map<String, Value>, key: &str) -> Result<String, String> {
    match obj.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_string()),
        Some(Value::String(_)) => Err(format!(
            "String must contain at least 1 character(s) at {key}"
        )),
        None | Some(Value::Null) => Err(format!("Required at {key}")),
        Some(other) => Err(format!(
            "Expected string, received {} at {key}",
            json_type_name(other)
        )),
    }
}

fn opt_trimmed_string(obj: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(s.trim().to_string())),
        Some(Value::String(_)) => Err(format!(
            "String must contain at least 1 character(s) at {key}"
        )),
        Some(other) => Err(format!(
            "Expected string, received {} at {key}",
            json_type_name(other)
        )),
    }
}

fn check_int(value: &Value, field: &str) -> Result<i64, String> {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| {
                    format!("Number must be less than or equal to 9223372036854775807 at {field}")
                })
            } else {
                Err(format!("Expected integer, received float at {field}"))
            }
        }
        other => Err(format!(
            "Expected number, received {} at {field}",
            json_type_name(other)
        )),
    }
}

fn opt_int(
    obj: &Map<String, Value>,
    key: &str,
    default: i64,
    min: i64,
    max: i64,
) -> Result<i64, String> {
    let value = match obj.get(key) {
        None | Some(Value::Null) => return Ok(default),
        Some(v) => v,
    };
    let n = check_int(value, key)?;
    if n < min {
        return Err(format!(
            "Number must be greater than or equal to {min} at {key}"
        ));
    }
    if n > max {
        return Err(format!(
            "Number must be less than or equal to {max} at {key}"
        ));
    }
    Ok(n)
}

pub fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

pub fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

pub fn rpc_error_with_null(code: i64, message: &str) -> Value {
    rpc_error(Value::Null, code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xianyu::inbox::InboxOptions;
    use tempfile::tempdir;

    #[test]
    fn redact_secrets_masks_tokens() {
        let text = "Bearer abcdef123456 xy_abcdef123456 token=supersecret authorization: 'abcdef'";
        let redacted = redact_secrets(text);
        assert!(!redacted.contains("abcdef123456"), "{redacted}");
        assert!(!redacted.contains("supersecret"), "{redacted}");
        assert!(redacted.contains("Bearer ***"));
        assert!(redacted.contains("xy_***"));
        assert!(redacted.contains("token=***"));
    }

    #[test]
    fn tool_definitions_have_expected_contracts() {
        let tools = tool_definitions();
        assert_eq!(tools.len(), 13);
        let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "xianyu_ack_messages",
                "xianyu_get_chat",
                "xianyu_get_item",
                "xianyu_get_item_images",
                "xianyu_get_item_skus",
                "xianyu_get_login_qr",
                "xianyu_login_status",
                "xianyu_read_inbox",
                "xianyu_search",
                "xianyu_send_chat_message",
                "xianyu_wait_for_messages",
                "xianyu_watch_chat",
                "xianyu_watch_status",
            ]
        );
        for tool in tools {
            assert_eq!(tool["outputSchema"]["type"], "object");
            assert_eq!(tool["outputSchema"]["additionalProperties"], false);
            assert_eq!(tool["execution"]["taskSupport"], "forbidden");
        }
        let send = tools
            .iter()
            .find(|t| t["name"] == "xianyu_send_chat_message")
            .unwrap();
        assert!(send["description"].as_str().unwrap().contains("验货宝"));
        assert!(SELLER_COMMUNICATION_RULES.contains("验货宝"));
        assert!(SELLER_COMMUNICATION_RULES.contains("purpose"));
    }

    #[test]
    fn success_and_failure_shapes() {
        let r = success_result(&json!({"a": 1}));
        assert_eq!(r["content"][0]["type"], "text");
        assert_eq!(
            serde_json::from_str::<Value>(r["content"][0]["text"].as_str().unwrap()).unwrap(),
            r["structuredContent"]
        );
        let err = failure_result(
            &XianyuError::new("custom_code", "failed with xy_super_secret_value")
                .with_detail("id", "123"),
        );
        assert_eq!(err["isError"], true);
        assert!(err.get("structuredContent").is_none());
        let body: Value =
            serde_json::from_str(err["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["code"], "custom_code");
        assert_eq!(body["details"]["id"], "123");
        assert!(!body["message"].as_str().unwrap().contains("super_secret"));
    }

    #[tokio::test]
    async fn input_validation_errors_are_tool_errors() {
        let dir = tempdir().unwrap();
        let svc: Arc<dyn XianyuToolService> = Arc::new(crate::xianyu::service::XianyuService::new(
            Arc::new(NullBrowser),
        ));
        let read_chat: crate::xianyu::inbox::ReadChatFn =
            Arc::new(|_, _| Box::pin(async { unreachable!() }));
        let inbox =
            InboxController::new(InboxOptions::new(dir.path().join("inbox.json"), read_chat));
        let mcp = McpServer::new(svc, inbox);
        let cases = [
            ("xianyu_search", json!({})),
            ("xianyu_search", json!({"keyword": "  "})),
            ("xianyu_search", json!({"keyword": "a", "page": 51})),
            ("xianyu_search", json!({"keyword": "a", "page": 1.5})),
            (
                "xianyu_send_chat_message",
                json!({"idOrUrl": "1", "text": "hi", "confirm": false}),
            ),
            (
                "xianyu_get_item_images",
                json!({"idOrUrl": "1", "indexes": []}),
            ),
            ("xianyu_ack_messages", json!({"ids": ["  "]})),
        ];
        for (name, args) in cases {
            let r = mcp.call_tool(name, args).await;
            assert_eq!(r["isError"], true, "{name}: {r}");
            assert!(r["content"][0]["text"]
                .as_str()
                .unwrap()
                .starts_with("MCP error -32602: Input validation error:"));
        }
        let unknown = mcp.call_tool("unknown_tool", json!({})).await;
        assert_eq!(unknown["isError"], true);
        assert_eq!(
            unknown["content"][0]["text"],
            "MCP error -32602: Tool unknown_tool not found"
        );
    }

    struct NullBrowser;
    #[async_trait::async_trait]
    impl crate::ego::browser::BrowserExecutor for NullBrowser {
        async fn execute(
            &self,
            _: &str,
            _: Option<u64>,
            _: &str,
        ) -> Result<Value, crate::ego::browser::BrowserExecutionError> {
            unreachable!()
        }
        async fn check_health(&self) -> Result<(), crate::ego::browser::BrowserExecutionError> {
            Ok(())
        }
    }
}

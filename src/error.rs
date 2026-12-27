use serde_json::{Map, Value};
use std::fmt;

pub mod codes {
    pub const INVALID_KEYWORD: &str = "invalid_keyword";
    pub const INVALID_PAGE: &str = "invalid_page";
    pub const INVALID_LIMIT: &str = "invalid_limit";
    pub const INVALID_ITEM_ID: &str = "invalid_item_id";
    pub const INVALID_IMAGE_INDEX: &str = "invalid_image_index";
    pub const IMAGES_NOT_FOUND: &str = "images_not_found";
    pub const IMAGE_DOWNLOAD: &str = "image_download_error";
    pub const INVALID_MESSAGE: &str = "invalid_message";
    pub const CONFIRMATION_REQUIRED: &str = "confirmation_required";
    pub const SEND_UNCONFIRMED: &str = "send_unconfirmed";
    pub const INVALID_ACK: &str = "invalid_ack";
    pub const WATCH_LIMIT_REACHED: &str = "watch_limit_reached";
    pub const BLOCKED: &str = "blocked";
    pub const NOT_FOUND: &str = "not_found";
    pub const PAGE_OUT_OF_RANGE: &str = "page_out_of_range";
    pub const TIMEOUT: &str = "timeout";
    pub const BROWSER_ERROR: &str = "browser_error";
    pub const PARSE_ERROR: &str = "parse_error";
    pub const GENERIC: &str = "xianyu_error";
}

#[derive(Debug, Clone)]
pub struct XianyuError {
    pub code: String,
    pub message: String,
    pub details: Option<Map<String, Value>>,
}

impl XianyuError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    pub fn generic(message: impl Into<String>) -> Self {
        Self::new(codes::GENERIC, message)
    }

    pub fn with_details(mut self, details: Map<String, Value>) -> Self {
        self.details = Some(details);
        self
    }

    pub fn with_detail(mut self, key: &str, value: impl Into<Value>) -> Self {
        let mut map = self.details.take().unwrap_or_default();
        map.insert(key.to_string(), value.into());
        self.details = Some(map);
        self
    }
}

impl fmt::Display for XianyuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for XianyuError {}

impl From<String> for XianyuError {
    fn from(value: String) -> Self {
        Self::generic(value)
    }
}

impl From<&str> for XianyuError {
    fn from(value: &str) -> Self {
        Self::generic(value)
    }
}

pub type XResult<T> = Result<T, XianyuError>;

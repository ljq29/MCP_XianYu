use crate::ego::browser::{BrowserExecutionError, BrowserExecutor};
use crate::error::{codes, XResult, XianyuError};
use crate::time::now_iso;
use crate::xianyu::chat::{self, ItemChatResult, SendChatMessageResult};
use crate::xianyu::image::{self, DownloadedImage};
use crate::xianyu::item;
use crate::xianyu::search::{self, SearchBrowserInput};
use crate::xianyu::sku::{self, ItemSkuResult};
use crate::xianyu::types::*;
use async_trait::async_trait;
use futures::future::BoxFuture;
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::Arc;

pub type ImageDownloader = Arc<
    dyn Fn(Vec<String>) -> BoxFuture<'static, Result<Vec<DownloadedImage>, String>> + Send + Sync,
>;

const DEFAULT_SEARCH_LIMIT: i64 = 20;
const MAX_SEARCH_LIMIT: i64 = 30;
const MAX_KEYWORD_LENGTH: usize = 100;
const SEARCH_TIMEOUT_MS: u64 = 45_000;
const SEARCH_PAGE_STEP_TIMEOUT_MS: u64 = 8_000;
const MAX_SEARCH_TIMEOUT_MS: u64 = 300_000;
const ITEM_TIMEOUT_MS: u64 = 60_000;
const DEFAULT_IMAGE_COUNT: usize = 3;
const MAX_IMAGE_COUNT: usize = 4;
const CHAT_DEFAULT_LIMIT: i64 = 20;
const CHAT_MAX_LIMIT: i64 = 50;
const CHAT_MAX_MESSAGE_LENGTH: usize = 2_000;
const CHAT_TIMEOUT_MS: u64 = 90_000;

pub struct XianyuService {
    browser: Arc<dyn BrowserExecutor>,
    image_downloader: ImageDownloader,
}

impl XianyuService {
    pub fn new(browser: Arc<dyn BrowserExecutor>) -> Self {
        let default_downloader: ImageDownloader = Arc::new(|urls| {
            Box::pin(async move {
                image::download_images(&urls, image::DownloadImagesOptions::default()).await
            })
        });
        Self {
            browser,
            image_downloader: default_downloader,
        }
    }

    pub fn with_image_downloader(mut self, downloader: ImageDownloader) -> Self {
        self.image_downloader = downloader;
        self
    }

    pub async fn search_inner(&self, input: SearchInput) -> XResult<SearchResult> {
        let keyword = input.keyword.trim().to_string();
        if keyword.is_empty() {
            return Err(XianyuError::new(
                codes::INVALID_KEYWORD,
                "keyword must be a non-empty string",
            ));
        }
        if keyword.encode_utf16().count() > MAX_KEYWORD_LENGTH {
            return Err(XianyuError::new(
                codes::INVALID_KEYWORD,
                format!("keyword must be {MAX_KEYWORD_LENGTH} characters or fewer"),
            ));
        }
        let page = input.page.unwrap_or(1);
        if !(1..=search::MAX_SEARCH_PAGE).contains(&page) {
            return Err(XianyuError::new(
                codes::INVALID_PAGE,
                format!(
                    "page must be an integer between 1 and {}",
                    search::MAX_SEARCH_PAGE
                ),
            ));
        }
        let limit = input.limit.unwrap_or(DEFAULT_SEARCH_LIMIT);
        if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
            return Err(XianyuError::new(
                codes::INVALID_LIMIT,
                format!("limit must be an integer between 1 and {MAX_SEARCH_LIMIT}"),
            ));
        }

        let timeout = search_timeout(page);
        let script = search::build_search_script(&SearchBrowserInput {
            keyword: keyword.clone(),
            page,
            limit,
        });
        let raw = self.execute(script, timeout, "search", "p1").await?;
        let status = raw.get("status").and_then(|v| v.as_str());
        if !raw.is_object() || !matches!(status, Some("ok" | "blocked")) {
            return Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu search returned an unexpected payload",
            ));
        }
        if status == Some("blocked") {
            let reason = display_reason(raw.get("reason"));
            return Err(XianyuError::new(
                codes::BLOCKED,
                format!("Xianyu blocked the search request: {reason}"),
            )
            .with_details(Map::from_iter([
                ("keyword".into(), Value::String(keyword)),
                ("page".into(), Value::from(page)),
            ])));
        }

        let total_pages = raw.get("totalPages").and_then(|v| v.as_i64());
        let page_out_of_range = raw
            .get("pageOutOfRange")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if page_out_of_range {
            let suffix = total_pages
                .map(|tp| format!(" (last page is {tp})"))
                .unwrap_or_default();
            return Err(XianyuError::new(
                codes::PAGE_OUT_OF_RANGE,
                format!("Search page {page} is beyond the last available page{suffix}"),
            )
            .with_details(Map::from_iter([
                ("page".into(), Value::from(page)),
                (
                    "totalPages".into(),
                    total_pages.map(Value::from).unwrap_or(Value::Null),
                ),
            ])));
        }

        let empty = Value::Array(Vec::new());
        let cards = raw.get("cards").filter(|v| v.is_array()).unwrap_or(&empty);
        let cards_len = cards.as_array().map(|a| a.len()).unwrap_or(0);
        let items = search::parse_search_cards_from_value(cards).map_err(|msg| {
            XianyuError::new(
                codes::PARSE_ERROR,
                format!("Failed to parse Xianyu search results: {msg}"),
            )
        })?;
        let items: Vec<SearchItem> = items.into_iter().take(limit as usize).collect();
        if cards_len > 0 && items.is_empty() {
            return Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu search returned cards but none could be parsed",
            )
            .with_details(Map::from_iter([
                ("keyword".into(), Value::String(keyword)),
                ("page".into(), Value::from(page)),
            ])));
        }

        Ok(SearchResult {
            keyword,
            page,
            page_size: limit,
            total_pages,
            count: items.len(),
            items,
        })
    }

    pub async fn get_item_inner(&self, input: ItemInput) -> XResult<ItemDetail> {
        let id = resolve_item_id(&input.id_or_url)?;
        let script = item::build_item_script(&id);
        let raw = self.execute(script, ITEM_TIMEOUT_MS, "item", "p2").await?;
        let status = raw.get("status").and_then(|v| v.as_str());
        if !raw.is_object() || !matches!(status, Some("ok" | "missing" | "blocked")) {
            return Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu item page returned an unexpected payload",
            ));
        }
        match status {
            Some("blocked") => {
                let reason = display_reason(raw.get("reason"));
                Err(XianyuError::new(
                    codes::BLOCKED,
                    format!("Xianyu blocked the item request: {reason}"),
                )
                .with_detail("id", id))
            }
            Some("missing") => {
                let reason = display_reason(raw.get("reason"));
                Err(XianyuError::new(
                    codes::NOT_FOUND,
                    format!("Xianyu item {id} was not found: {reason}"),
                )
                .with_detail("id", id))
            }
            Some("ok") => {
                let required_arrays_ok = ["attributes", "images", "services", "discounts"]
                    .iter()
                    .all(|key| raw.get(*key).map(|v| v.is_array()).unwrap_or(false));
                if !required_arrays_ok {
                    return Err(XianyuError::new(
                        codes::PARSE_ERROR,
                        "Failed to parse Xianyu item detail: malformed detail payload",
                    ));
                }
                item::parse_item_detail_from_value(&raw, &now_iso()).map_err(|msg| {
                    XianyuError::new(
                        codes::PARSE_ERROR,
                        format!("Failed to parse Xianyu item detail: {msg}"),
                    )
                })
            }
            _ => Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu item page returned an unexpected payload",
            )),
        }
    }

    pub async fn get_skus_inner(&self, input: ItemInput) -> XResult<ItemSkuResult> {
        let id = resolve_item_id(&input.id_or_url)?;
        let script = sku::build_sku_script(&id);
        let raw = self.execute(script, ITEM_TIMEOUT_MS, "SKU", "p3").await?;
        let status = raw.get("status").and_then(|v| v.as_str());
        if !raw.is_object() || !matches!(status, Some("ok" | "missing" | "blocked")) {
            return Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu SKU request returned an unexpected payload",
            ));
        }
        match status {
            Some("blocked") => Err(XianyuError::new(
                codes::BLOCKED,
                format!(
                    "Xianyu blocked the SKU request: {}",
                    display_reason(raw.get("reason"))
                ),
            )),
            Some("missing") => Err(XianyuError::new(
                codes::NOT_FOUND,
                format!(
                    "Xianyu item {id} was not found: {}",
                    display_reason(raw.get("reason"))
                ),
            )),
            Some("ok") => {
                sku::parse_sku_data(&id, raw.get("data").unwrap_or(&Value::Null), &now_iso())
                    .map_err(|msg| {
                        XianyuError::new(
                            codes::PARSE_ERROR,
                            format!("Failed to parse Xianyu SKU data: {msg}"),
                        )
                    })
            }
            _ => Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu SKU request returned an unexpected payload",
            )),
        }
    }

    pub async fn get_item_images_inner(&self, input: ItemImagesInput) -> XResult<ItemImagesResult> {
        if let Some(indexes) = &input.indexes {
            if indexes.is_empty()
                || indexes.len() > MAX_IMAGE_COUNT
                || indexes.iter().any(|i| *i < 1)
            {
                return Err(XianyuError::new(
                    codes::INVALID_IMAGE_INDEX,
                    format!("indexes must contain 1-{MAX_IMAGE_COUNT} positive integers"),
                ));
            }
        }
        let detail = self
            .get_item_inner(ItemInput {
                id_or_url: input.id_or_url,
            })
            .await?;
        if detail.images.is_empty() {
            return Err(XianyuError::new(
                codes::IMAGES_NOT_FOUND,
                format!("Xianyu item {} has no images", detail.id),
            ));
        }
        let indexes: Vec<usize> = match &input.indexes {
            None => (1..=detail.images.len().min(DEFAULT_IMAGE_COUNT)).collect(),
            Some(raw) => {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for idx in raw {
                    let idx_usize = *idx as usize;
                    if seen.insert(idx_usize) {
                        out.push(idx_usize);
                    }
                }
                out
            }
        };
        if indexes.iter().any(|i| *i > detail.images.len()) {
            return Err(XianyuError::new(
                codes::INVALID_IMAGE_INDEX,
                format!(
                    "image index exceeds the item's {} available images",
                    detail.images.len()
                ),
            ));
        }
        let urls: Vec<String> = indexes
            .iter()
            .map(|i| detail.images[i - 1].clone())
            .collect();
        let downloaded = (self.image_downloader)(urls).await.map_err(|msg| {
            XianyuError::new(
                codes::IMAGE_DOWNLOAD,
                format!("Failed to download item images: {msg}"),
            )
        })?;
        if downloaded.len() != indexes.len() {
            return Err(XianyuError::new(
                codes::IMAGE_DOWNLOAD,
                "Image downloader returned an unexpected result count",
            ));
        }
        let images = downloaded
            .into_iter()
            .zip(indexes)
            .map(|(d, index)| crate::xianyu::types::ItemImageContent {
                index,
                url: d.url,
                mime_type: d.mime_type,
                data: d.data,
                byte_length: d.byte_length,
            })
            .collect::<Vec<_>>();
        let count = images.len();
        Ok(ItemImagesResult {
            id: detail.id,
            total_images: detail.images.len(),
            count,
            images,
        })
    }

    pub async fn get_chat_inner(
        &self,
        input: ChatInput,
        options: ChatReadOptions,
    ) -> XResult<ItemChatResult> {
        let id = resolve_item_id(&input.id_or_url)?;
        let limit = input.limit.unwrap_or(CHAT_DEFAULT_LIMIT);
        if !(1..=CHAT_MAX_LIMIT).contains(&limit) {
            return Err(XianyuError::new(
                codes::INVALID_LIMIT,
                format!("limit must be an integer between 1 and {CHAT_MAX_LIMIT}"),
            ));
        }
        let page_label = options
            .page_label
            .clone()
            .unwrap_or_else(|| "p2".to_string());
        let script_opts = chat::ChatScriptOptions {
            page_label: Some(page_label.clone()),
            conversation_id: options.conversation_id.clone(),
        };
        let script = chat::build_chat_read_script(&id, limit, &script_opts)
            .map_err(|e| XianyuError::new(codes::PARSE_ERROR, e))?;
        let data = self
            .execute_chat(script, &id, "chat read", &page_label)
            .await?;
        chat::parse_chat_data(&id, &data, &now_iso()).map_err(|msg| {
            XianyuError::new(
                codes::PARSE_ERROR,
                format!("Failed to parse Xianyu chat: {msg}"),
            )
        })
    }

    pub async fn send_chat_message_inner(
        &self,
        input: SendChatMessageInput,
    ) -> XResult<SendChatMessageResult> {
        if !input.confirm {
            return Err(XianyuError::new(
                codes::CONFIRMATION_REQUIRED,
                "Sending a chat message requires confirm=true after explicit user approval",
            ));
        }
        if input.text.trim().is_empty()
            || input.text.encode_utf16().count() > CHAT_MAX_MESSAGE_LENGTH
        {
            return Err(XianyuError::new(
                codes::INVALID_MESSAGE,
                format!("text must be a non-empty string of at most {CHAT_MAX_MESSAGE_LENGTH} characters"),
            ));
        }
        let id = resolve_item_id(&input.id_or_url)?;
        let script =
            chat::build_chat_send_script(&id, &input.text, &chat::ChatScriptOptions::default())
                .map_err(|e| XianyuError::new(codes::PARSE_ERROR, e))?;
        let data = self.execute_chat(script, &id, "chat send", "p2").await?;
        chat::parse_sent_message(&id, &data, &input.text, &now_iso()).map_err(|msg| {
            XianyuError::new(
                codes::PARSE_ERROR,
                format!("Failed to verify the sent Xianyu message: {msg}"),
            )
        })
    }

    async fn execute_chat(
        &self,
        script: String,
        id: &str,
        action: &str,
        lane: &str,
    ) -> XResult<Value> {
        let raw = self.execute(script, CHAT_TIMEOUT_MS, action, lane).await?;
        let status = raw.get("status").and_then(|v| v.as_str());
        if !raw.is_object() || !matches!(status, Some("ok" | "missing" | "blocked" | "unconfirmed"))
        {
            return Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu chat returned an unexpected payload",
            ));
        }
        let reason = display_reason(raw.get("reason"));
        match status {
            Some("blocked") => Err(XianyuError::new(
                codes::BLOCKED,
                format!("Xianyu blocked the {action} request: {reason}"),
            )
            .with_detail("id", id)),
            Some("missing") => Err(XianyuError::new(
                codes::NOT_FOUND,
                format!("Xianyu {action} target was not found: {reason}"),
            )
            .with_detail("id", id)),
            Some("unconfirmed") => {
                let mut details = Map::new();
                details.insert("id".into(), Value::String(id.to_string()));
                if let Some(obj) = raw.get("detail").and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        details.insert(k.clone(), v.clone());
                    }
                }
                Err(XianyuError::new(
                    codes::SEND_UNCONFIRMED,
                    format!("Xianyu {action} was not confirmed: {reason}"),
                )
                .with_details(details))
            }
            Some("ok") => Ok(raw.get("data").cloned().unwrap_or(Value::Null)),
            _ => Err(XianyuError::new(
                codes::PARSE_ERROR,
                "Xianyu chat returned an unexpected payload",
            )),
        }
    }

    async fn execute(
        &self,
        script: String,
        timeout_ms: u64,
        action: &str,
        lane: &str,
    ) -> XResult<Value> {
        self.browser
            .execute(&script, Some(timeout_ms), lane)
            .await
            .map_err(|err: BrowserExecutionError| {
                let msg = err.message.clone();
                let timeout_re = Regex::new(r"(?i)timed?\s*out|timeout").unwrap();
                let code = if timeout_re.is_match(&msg) {
                    codes::TIMEOUT
                } else {
                    codes::BROWSER_ERROR
                };
                XianyuError::new(code, format!("Xianyu {action} failed: {msg}"))
            })
    }
}

#[async_trait]
impl XianyuToolService for XianyuService {
    async fn search(&self, input: SearchInput) -> XResult<SearchResult> {
        self.search_inner(input).await
    }
    async fn get_item(&self, input: ItemInput) -> XResult<ItemDetail> {
        self.get_item_inner(input).await
    }
    async fn get_skus(&self, input: ItemInput) -> XResult<ItemSkuResult> {
        self.get_skus_inner(input).await
    }
    async fn get_item_images(&self, input: ItemImagesInput) -> XResult<ItemImagesResult> {
        self.get_item_images_inner(input).await
    }
    async fn get_chat(
        &self,
        input: ChatInput,
        options: ChatReadOptions,
    ) -> XResult<ItemChatResult> {
        self.get_chat_inner(input, options).await
    }
    async fn send_chat_message(
        &self,
        input: SendChatMessageInput,
    ) -> XResult<SendChatMessageResult> {
        self.send_chat_message_inner(input).await
    }

    fn supports_health_check(&self) -> bool {
        true
    }

    async fn check_health(&self) -> Result<(), String> {
        self.browser.check_health().await.map_err(|e| e.message)
    }
}

fn resolve_item_id(value: &str) -> XResult<String> {
    let id_or_url = value.trim();
    if id_or_url.is_empty() {
        return Err(XianyuError::new(
            codes::INVALID_ITEM_ID,
            "idOrUrl must be a Xianyu item id or url",
        ));
    }
    search::extract_item_id(id_or_url).ok_or_else(|| {
        XianyuError::new(
            codes::INVALID_ITEM_ID,
            format!("idOrUrl is not a Xianyu item id or url: {id_or_url}"),
        )
    })
}

fn display_reason(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => "undefined".to_string(),
    }
}

fn search_timeout(page: i64) -> u64 {
    let navigation_steps = (page - 1).max(0) as u64;
    (SEARCH_TIMEOUT_MS + navigation_steps * SEARCH_PAGE_STEP_TIMEOUT_MS).min(MAX_SEARCH_TIMEOUT_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    struct FakeBrowser {
        calls: Mutex<Vec<(String, Option<u64>, String)>>,
        responder: Arc<dyn Fn() -> Result<Value, String> + Send + Sync>,
    }

    #[async_trait]
    impl BrowserExecutor for FakeBrowser {
        async fn execute(
            &self,
            script: &str,
            timeout_ms: Option<u64>,
            lane: &str,
        ) -> Result<Value, BrowserExecutionError> {
            self.calls
                .lock()
                .unwrap()
                .push((script.to_string(), timeout_ms, lane.to_string()));
            (self.responder)().map_err(|msg| BrowserExecutionError {
                message: msg,
                space_id: None,
                output: String::new(),
                script: None,
                remote_name: None,
                remote_stack: None,
            })
        }
        async fn check_health(&self) -> Result<(), BrowserExecutionError> {
            Ok(())
        }
    }

    fn card(i: u32) -> Value {
        json!({
            "href": format!("https://www.goofish.com/item?id=11057341477{i}"),
            "titleAttr": "vivo iQOO 11 Pro",
            "titleText": "vivo iQOO 11 Pro",
            "price": { "sign": "¥", "number": "699", "decimal": "", "text": "¥699" },
            "notes": [{ "text": "2人想要", "title": "2人想要", "strikeThrough": false }],
            "sellerText": "广东",
            "sellerLabels": ["卖家信用极好"],
            "imageSrc": null
        })
    }

    fn search_page(cards: Value) -> Value {
        json!({
            "status": "ok", "requestedPage": 2, "reachedPage": 2, "totalPages": 50,
            "noResults": false, "pageOutOfRange": false, "cards": cards
        })
    }

    fn item_detail(images: Value) -> Value {
        json!({
            "status": "ok", "requestedId": "1107408813172",
            "url": "https://www.goofish.com/item?id=1107408813172",
            "documentTitle": "Switch 健身环大冒险 卡带有包装_闲鱼",
            "price": { "symbol": "¥", "number": "170", "origin": "原价¥400", "shipping": "包邮", "fans": null },
            "wantText": "3人想要", "viewText": "92浏览",
            "description": "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带",
            "attributes": [{ "name": "品牌", "value": "Nintendo Switch" }],
            "seller": { "url": "https://www.goofish.com/personal?userId=3073438456", "name": "奎桑提的神秘商店",
                "labels": ["乐东", "34分钟前来过", "来闲鱼8年", "卖出102件宝贝", "好评率92%"] },
            "images": images, "services": ["担保交易"], "discounts": [], "directBuy": null,
            "expandClicked": false, "expandError": null
        })
    }

    fn service_with<F>(responder: F) -> (XianyuService, Arc<FakeBrowser>)
    where
        F: Fn() -> Result<Value, String> + Send + Sync + 'static,
    {
        let browser = Arc::new(FakeBrowser {
            calls: Mutex::new(Vec::new()),
            responder: Arc::new(responder),
        });
        (XianyuService::new(browser.clone()), browser)
    }

    #[tokio::test]
    async fn search_validates_and_maps() {
        let (s, b) = service_with(|| Ok(search_page(json!([card(1)]))));
        assert_eq!(
            s.search(SearchInput {
                keyword: "  ".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
            "invalid_keyword"
        );
        assert_eq!(
            s.search(SearchInput {
                keyword: "x".repeat(101),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
            "invalid_keyword"
        );
        assert_eq!(
            s.search(SearchInput {
                keyword: "手机".into(),
                page: Some(51),
                limit: None
            })
            .await
            .unwrap_err()
            .code,
            "invalid_page"
        );
        assert_eq!(
            s.search(SearchInput {
                keyword: "手机".into(),
                page: None,
                limit: Some(31)
            })
            .await
            .unwrap_err()
            .code,
            "invalid_limit"
        );
        assert!(b.calls.lock().unwrap().is_empty());
        let r = s
            .search(SearchInput {
                keyword: "  手机  ".into(),
                page: Some(2),
                limit: Some(20),
            })
            .await
            .unwrap();
        assert_eq!(r.keyword, "手机");
        assert_eq!(r.page_size, 20);
        assert_eq!(r.count, 1);
        assert_eq!(r.items[0].price, Some(699.0));
        {
            let calls = b.calls.lock().unwrap();
            assert_eq!(calls[0].1, Some(53_000));
            assert_eq!(calls[0].2, "p1");
            assert!(calls[0]
                .0
                .contains("\"keyword\":\"手机\",\"page\":2,\"limit\":20"));
        }
        let r2 = s
            .search(SearchInput {
                keyword: "手机".into(),
                page: Some(50),
                limit: Some(30),
            })
            .await
            .unwrap();
        assert_eq!(r2.page, 50);
        assert_eq!(b.calls.lock().unwrap().last().unwrap().1, Some(300_000));
    }

    #[tokio::test]
    async fn search_error_branches() {
        let (blocked, _) =
            service_with(|| Ok(json!({ "status": "blocked", "reason": "login required" })));
        assert_eq!(
            blocked
                .search(SearchInput {
                    keyword: "手机".into(),
                    ..Default::default()
                })
                .await
                .unwrap_err()
                .code,
            "blocked"
        );

        let mut oor = search_page(json!([]));
        oor["pageOutOfRange"] = json!(true);
        let (s, _) = service_with(move || Ok(oor.clone()));
        let err = s
            .search(SearchInput {
                keyword: "手机".into(),
                page: Some(49),
                limit: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, "page_out_of_range");
        assert!(err.message.contains("(last page is 50)"));

        let (s, _) = service_with(|| {
            Ok(search_page(
                json!([{ "href": "https://example.com/not-an-item" }]),
            ))
        });
        assert_eq!(
            s.search(SearchInput {
                keyword: "手机".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
            "parse_error"
        );

        let (s, _) = service_with(|| Err("Navigation timeout of 45000 ms exceeded".into()));
        assert_eq!(
            s.search(SearchInput {
                keyword: "手机".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
            "timeout"
        );
        let (s, _) = service_with(|| Err("boom".into()));
        assert_eq!(
            s.search(SearchInput {
                keyword: "手机".into(),
                ..Default::default()
            })
            .await
            .unwrap_err()
            .code,
            "browser_error"
        );
    }

    #[tokio::test]
    async fn item_sku_images_branches() {
        let urls = json!([
            "https://img.alicdn.com/bao/uploaded/i2/3073438456/1-0-xy_item.jpg",
            "https://img.alicdn.com/bao/uploaded/i2/3073438456/2-0-xy_item.jpg",
            "https://img.alicdn.com/bao/uploaded/i2/3073438456/3-0-xy_item.jpg"
        ]);
        let (s, b) = service_with(move || Ok(item_detail(urls.clone())));
        let detail = s
            .get_item(ItemInput {
                id_or_url: "https://www.goofish.com/item?id=1107408813172&categoryId=1".into(),
            })
            .await
            .unwrap();
        assert_eq!(detail.id, "1107408813172");
        assert_eq!(detail.title, "Switch 健身环大冒险 卡带有包装");
        assert_eq!(b.calls.lock().unwrap()[0].2, "p2");
        assert!(
            s.get_item(ItemInput {
                id_or_url: "hello".into()
            })
            .await
            .unwrap_err()
            .code
                == "invalid_item_id"
        );

        let captured = Arc::new(Mutex::new(Vec::<Vec<String>>::new()));
        let cap_clone = captured.clone();
        let s2 = XianyuService::new(b.clone()).with_image_downloader(Arc::new(move |u| {
            cap_clone.lock().unwrap().push(u.clone());
            Box::pin(async move {
                Ok(u.into_iter()
                    .map(|url| DownloadedImage {
                        url,
                        mime_type: "image/jpeg".into(),
                        data: "aGVsbG8=".into(),
                        byte_length: 5,
                    })
                    .collect())
            })
        }));
        let imgs = s2
            .get_item_images(ItemImagesInput {
                id_or_url: "1107408813172".into(),
                indexes: Some(vec![3, 1, 3]),
            })
            .await
            .unwrap();
        assert_eq!(
            imgs.images.iter().map(|i| i.index).collect::<Vec<_>>(),
            vec![3, 1]
        );
        assert_eq!(captured.lock().unwrap()[0].len(), 2);

        let defaults = s2
            .get_item_images(ItemImagesInput {
                id_or_url: "1107408813172".into(),
                indexes: None,
            })
            .await
            .unwrap();
        assert_eq!(
            defaults.images.iter().map(|i| i.index).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        assert_eq!(
            s2.get_item_images(ItemImagesInput {
                id_or_url: "1107408813172".into(),
                indexes: Some(vec![9])
            })
            .await
            .unwrap_err()
            .code,
            "invalid_image_index"
        );
    }

    #[tokio::test]
    async fn chat_and_send_branches() {
        let chat_data = json!({
            "sellerId": "3073438456", "sellerName": "电脑外设供应商", "conversationId": "chat-42",
            "url": "https://www.goofish.com/im?conversationId=chat-42",
            "messages": [{ "text": "你好，键盘还在吗？", "sender": "me", "time": "10:01" }, { "text": "在的", "sender": "seller", "time": "10:02" }]
        });
        let (s, b) = service_with(move || {
            Ok(json!({ "status": "ok", "requestedId": "1107408813172", "data": chat_data.clone() }))
        });
        let chat = s
            .get_chat(
                ChatInput {
                    id_or_url: "1107408813172".into(),
                    limit: Some(10),
                },
                ChatReadOptions::default(),
            )
            .await
            .unwrap();
        assert_eq!(chat.conversation_id.as_deref(), Some("chat-42"));
        assert_eq!(b.calls.lock().unwrap()[0].2, "p2");

        s.get_chat(
            ChatInput {
                id_or_url: "1107408813172".into(),
                limit: Some(50),
            },
            ChatReadOptions {
                page_label: Some("p4".into()),
                conversation_id: Some("chat-42".into()),
            },
        )
        .await
        .unwrap();
        assert_eq!(b.calls.lock().unwrap().last().unwrap().2, "p4");
        assert!(b
            .calls
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .0
            .contains("\"conversationId\":\"chat-42\""));

        assert_eq!(
            s.send_chat_message(SendChatMessageInput {
                id_or_url: "1107408813172".into(),
                text: "你好".into(),
                confirm: false
            })
            .await
            .unwrap_err()
            .code,
            "confirmation_required"
        );
        assert_eq!(
            s.send_chat_message(SendChatMessageInput {
                id_or_url: "1107408813172".into(),
                text: "   ".into(),
                confirm: true
            })
            .await
            .unwrap_err()
            .code,
            "invalid_message"
        );

        let (s3, _) = service_with(|| {
            Ok(
                json!({ "status": "unconfirmed", "requestedId": "1107408813172", "reason": "input was not cleared after send", "detail": { "inputCleared": false, "messageAppeared": true } }),
            )
        });
        let err = s3
            .send_chat_message(SendChatMessageInput {
                id_or_url: "1107408813172".into(),
                text: "你好".into(),
                confirm: true,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, "send_unconfirmed");
        let details = err.details.unwrap();
        assert_eq!(details.get("inputCleared"), Some(&json!(false)));
    }
}

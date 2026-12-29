use serde_json::{json, Value};
use std::sync::Arc;
use xianyu_mcp::error::{XResult, XianyuError};
use xianyu_mcp::mcp::{tool_definitions, McpServer, SERVER_VERSION};
use xianyu_mcp::xianyu::chat::{
    ChatMessage, ItemChatResult, SendChatMessageResult, SendReceipt, SendServerAck,
};
use xianyu_mcp::xianyu::inbox::{InboxController, InboxOptions};
use xianyu_mcp::xianyu::sku::{ItemSkuResult, SkuOption, SkuSpecification, SkuVariant};
use xianyu_mcp::xianyu::types::*;

const ITEM_ID: &str = "1100375123917";
const FETCHED_AT: &str = "2026-12-16T00:00:00.000Z";

struct StubService {
    fail_search_with_page: bool,
}

#[async_trait::async_trait]
impl XianyuToolService for StubService {
    async fn search(&self, input: SearchInput) -> XResult<SearchResult> {
        if self.fail_search_with_page {
            return Err(XianyuError::new(
                "page_out_of_range",
                "Search page 2 is beyond the last available page",
            )
            .with_details(
                [("page".into(), json!(2)), ("totalPages".into(), json!(1))]
                    .into_iter()
                    .collect(),
            ));
        }
        Ok(SearchResult {
            keyword: input.keyword,
            page: input.page.unwrap_or(1),
            page_size: input.limit.unwrap_or(20),
            total_pages: Some(3),
            count: 1,
            items: vec![SearchItem {
                id: ITEM_ID.into(),
                url: format!("https://www.goofish.com/item?id={ITEM_ID}"),
                category_id: None,
                title: "机械键盘".into(),
                summary: "机械键盘".into(),
                price_text: Some("¥199".into()),
                price: Some(199.0),
                original_price: None,
                want_text: Some("2人想要".into()),
                location: Some("广东".into()),
                seller_labels: vec!["卖家信用极好".into()],
                image_url: None,
            }],
        })
    }

    async fn get_item(&self, _: ItemInput) -> XResult<ItemDetail> {
        Ok(ItemDetail {
            id: ITEM_ID.into(),
            url: format!("https://www.goofish.com/item?id={ITEM_ID}"),
            title: "机械键盘".into(),
            description: "机械键盘描述".into(),
            price_text: Some("¥199".into()),
            price_min: Some(199.0),
            price_max: Some(199.0),
            shipping_text: Some("包邮".into()),
            promotions: vec![],
            services: vec![],
            want_text: Some("2人想要".into()),
            view_text: None,
            seller: SellerDetail {
                id: Some("seller-1".into()),
                name: Some("卖家".into()),
                url: None,
                location: Some("广东".into()),
                last_active: None,
                account_age: None,
                sold_text: None,
                rating_text: None,
            },
            attributes: vec![ItemAttribute {
                name: "品牌".into(),
                value: "其他".into(),
            }],
            images: vec!["https://img.alicdn.com/bao/uploaded/a.jpg".into()],
            fetched_at: FETCHED_AT.into(),
            warnings: vec![],
        })
    }

    async fn get_skus(&self, _: ItemInput) -> XResult<ItemSkuResult> {
        Ok(ItemSkuResult {
            id: ITEM_ID.into(),
            url: format!("https://www.goofish.com/item?id={ITEM_ID}"),
            has_sku: true,
            selected_sku_id: None,
            price_text: Some("¥199-299".into()),
            price_min: Some(199.0),
            price_max: Some(299.0),
            specifications: vec![SkuSpecification {
                id: "spec-1".into(),
                name: "颜色".into(),
                options: vec![SkuOption {
                    id: "opt-1".into(),
                    value: "黑色".into(),
                    selectable: true,
                    selected: false,
                }],
            }],
            variants: vec![SkuVariant {
                id: "sku-1".into(),
                path: "opt-1".into(),
                specifications: vec![ItemAttribute {
                    name: "颜色".into(),
                    value: "黑色".into(),
                }],
                price: Some(199.0),
                price_text: Some("¥199".into()),
                quantity: Some(3.0),
                sold_out: false,
                image_url: None,
            }],
            fetched_at: FETCHED_AT.into(),
        })
    }

    async fn get_item_images(&self, _: ItemImagesInput) -> XResult<ItemImagesResult> {
        Ok(ItemImagesResult {
            id: ITEM_ID.into(),
            total_images: 2,
            count: 1,
            images: vec![ItemImageContent {
                index: 1,
                url: "https://img.alicdn.com/bao/uploaded/a.jpg".into(),
                mime_type: "image/jpeg".into(),
                data: "aGVsbG8=".into(),
                byte_length: 5,
            }],
        })
    }

    async fn get_chat(&self, _: ChatInput, _: ChatReadOptions) -> XResult<ItemChatResult> {
        Ok(chat_fixture(ITEM_ID))
    }

    async fn send_chat_message(
        &self,
        input: SendChatMessageInput,
    ) -> XResult<SendChatMessageResult> {
        Ok(SendChatMessageResult {
            item_id: input.id_or_url,
            seller_id: Some("seller-1".into()),
            seller_name: Some("卖家".into()),
            conversation_id: Some("chat-1".into()),
            sent: true,
            message: input.text,
            sent_at: FETCHED_AT.into(),
            receipt: SendReceipt {
                basis: "dom+server".into(),
                input_cleared: true,
                message_appeared: true,
                delivery_status: Some("sent".into()),
                message_id: Some("m-2".into()),
                server_ack: Some(SendServerAck {
                    method: "POST".into(),
                    url: "https://www.goofish.com/api/sendMessage".into(),
                    http_status: Some(200),
                    ok: Some(true),
                    message_id: Some("m-2".into()),
                    response_snippet: Some("{}".into()),
                }),
            },
        })
    }

    async fn get_login_qr(&self, input: LoginQrInput) -> XResult<LoginQrOutput> {
        Ok(LoginQrOutput {
            result: LoginQrResult {
                status: "waiting_scan".into(),
                qr_text: Some("https://passport.goofish.com/qrcodeCheck.htm?lgToken=stub".into()),
                terminal_qr: Some("████\n█  █\n████".into()),
                image_path: Some("C:/temp/qr.png".into()),
                expires_in_seconds: 120,
                already_logged_in: false,
                message: "scan".into(),
                fetched_at: FETCHED_AT.into(),
            },
            png_base64: if input.include_image {
                Some("aGVsbG8=".into())
            } else {
                None
            },
        })
    }

    async fn get_login_status(&self, _: LoginStatusInput) -> XResult<LoginStatusResult> {
        Ok(LoginStatusResult {
            status: "logged_in".into(),
            logged_in: true,
            last_qr_code_status: Some("CONFIRMED".into()),
            reason: Some("ok".into()),
            checked_at: FETCHED_AT.into(),
        })
    }

    async fn get_login_state(&self) -> XResult<LoginStateResult> {
        Ok(LoginStateResult {
            logged_in: false,
            nickname: None,
            checked_at: FETCHED_AT.into(),
        })
    }

    async fn logout_login(&self) -> XResult<LogoutResult> {
        Ok(LogoutResult {
            logged_out: true,
            logged_in: false,
            message: "ok".into(),
            checked_at: FETCHED_AT.into(),
        })
    }
}

fn chat_fixture(id: &str) -> ItemChatResult {
    ItemChatResult {
        item_id: id.to_string(),
        seller_id: Some("seller-1".into()),
        seller_name: Some("卖家".into()),
        conversation_id: Some("chat-1".into()),
        url: "https://www.goofish.com/im?conversationId=chat-1".to_string(),
        messages: vec![ChatMessage {
            sender: "seller".into(),
            text: "在的".into(),
            time: Some("10:01".into()),
            status: None,
            message_id: None,
        }],
        fetched_at: FETCHED_AT.into(),
    }
}

async fn make_mcp(fail_search_with_page: bool) -> (Arc<McpServer>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let svc = Arc::new(StubService {
        fail_search_with_page,
    });
    let svc_for_chat = svc.clone();
    let read_chat: xianyu_mcp::xianyu::inbox::ReadChatFn = Arc::new(move |id, _cid| {
        let _ = id;
        let s = svc_for_chat.clone();
        Box::pin(async move {
            s.get_chat(ChatInput::default(), ChatReadOptions::default())
                .await
        })
    });
    let inbox = InboxController::new(InboxOptions::new(dir.path().join("inbox.json"), read_chat));
    let mcp = McpServer::new(svc, inbox);
    (mcp, dir)
}

fn assert_valid_success(result: &Value) -> &Value {
    assert_ne!(result["isError"], json!(true), "unexpected error: {result}");
    let structured = result.get("structuredContent").expect("structuredContent");
    let text = result["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(&parsed, structured, "text and structuredContent must match");
    structured
}

#[tokio::test]
async fn every_tool_success_payload_validates_and_has_expected_shape() {
    let (mcp, _dir) = make_mcp(false).await;
    let calls = [
        ("xianyu_search", json!({"keyword": "机械键盘"})),
        ("xianyu_get_item", json!({"idOrUrl": ITEM_ID})),
        ("xianyu_get_item_skus", json!({"idOrUrl": ITEM_ID})),
        (
            "xianyu_get_item_images",
            json!({"idOrUrl": ITEM_ID, "indexes": [1]}),
        ),
        ("xianyu_get_chat", json!({"idOrUrl": ITEM_ID})),
        (
            "xianyu_send_chat_message",
            json!({"idOrUrl": "1100375123918", "text": "还在吗", "confirm": true}),
        ),
        (
            "xianyu_watch_chat",
            json!({"idOrUrl": ITEM_ID, "active": true}),
        ),
        (
            "xianyu_wait_for_messages",
            json!({"idOrUrl": ITEM_ID, "timeoutSeconds": 1}),
        ),
        ("xianyu_read_inbox", json!({"idOrUrl": ITEM_ID})),
        ("xianyu_ack_messages", json!({"idOrUrl": ITEM_ID})),
        ("xianyu_watch_status", json!({})),
        ("xianyu_get_login_qr", json!({"includeImage": true})),
        ("xianyu_login_status", json!({"timeoutSeconds": 5})),
        (
            "xianyu_watch_chat",
            json!({"idOrUrl": ITEM_ID, "active": false}),
        ),
    ];
    for (name, args) in calls {
        let r = mcp.call_tool(name, args).await;
        assert_valid_success(&r);
    }

    let images = mcp
        .call_tool(
            "xianyu_get_item_images",
            json!({"idOrUrl": ITEM_ID, "indexes": [1]}),
        )
        .await;
    let s = assert_valid_success(&images);
    assert_eq!(s["images"][0]["index"], 1);
    assert!(s["images"][0].get("data").is_none());
    let image_blocks = images["content"].as_array().unwrap();
    assert_eq!(image_blocks.len(), 2);
    assert_eq!(image_blocks[1]["type"], "image");
    assert_eq!(image_blocks[1]["data"], "aGVsbG8=");
    assert_eq!(image_blocks[1]["mimeType"], "image/jpeg");

    let qr_no_image = mcp.call_tool("xianyu_get_login_qr", json!({})).await;
    assert_valid_success(&qr_no_image);
    assert_eq!(qr_no_image["content"].as_array().unwrap().len(), 1);

    let qr_with_image = mcp
        .call_tool("xianyu_get_login_qr", json!({"includeImage": true}))
        .await;
    assert_valid_success(&qr_with_image);
    let qr_blocks = qr_with_image["content"].as_array().unwrap();
    assert_eq!(qr_blocks.len(), 2);
    assert_eq!(qr_blocks[1]["type"], "image");
    assert_eq!(qr_blocks[1]["mimeType"], "image/png");

    for bad in [json!({"timeoutSeconds": 0}), json!({"timeoutSeconds": 61})] {
        let r = mcp.call_tool("xianyu_login_status", bad).await;
        assert_eq!(r["isError"], true);
    }

    // Send auto-watches its conversation in the real inbox.
    let status = mcp.call_tool("xianyu_watch_status", json!({})).await;
    let st = assert_valid_success(&status);
    assert_eq!(st["watcher"]["intervalMs"], 30_000);
    assert_eq!(st["watcher"]["maxWatched"], 10);
    assert!(st["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["itemId"] == "1100375123918"));

    let rejected = mcp
        .call_tool("xianyu_search", json!({"keyword": "机械键盘", "page": 51}))
        .await;
    assert_eq!(rejected["isError"], true);

    let ack_empty = mcp.call_tool("xianyu_ack_messages", json!({})).await;
    assert_eq!(ack_empty["isError"], true);
    let ack_body: Value =
        serde_json::from_str(ack_empty["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(ack_body["code"], "invalid_ack");
}

#[tokio::test]
async fn failures_preserve_code_message_details_and_have_no_structured_content() {
    let (mcp, _dir) = make_mcp(true).await;
    let r = mcp
        .call_tool("xianyu_search", json!({"keyword": "机械键盘", "page": 2}))
        .await;
    assert_eq!(r["isError"], true);
    assert!(r.get("structuredContent").is_none());
    let text = r["content"][0]["text"].as_str().unwrap();
    assert!(!text.contains("\n"), "failure text is compact JSON: {text}");
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(
        parsed,
        json!({
            "code": "page_out_of_range",
            "message": "Search page 2 is beyond the last available page",
            "details": { "page": 2, "totalPages": 1 }
        })
    );

    let tools = tool_definitions();
    let _ = tools;
    let ver = env!("CARGO_PKG_VERSION");
    assert_eq!(SERVER_VERSION, ver);
}

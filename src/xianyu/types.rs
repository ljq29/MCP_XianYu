use crate::error::XResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize, Serializer};

use super::chat::{ItemChatResult, SendChatMessageResult};
pub use super::login::{
    LoginQrInput, LoginQrOutput, LoginQrResult, LoginStateResult, LoginStatusInput,
    LoginStatusResult, LogoutResult,
};
use super::sku::ItemSkuResult;

pub fn serialize_opt_number<S: Serializer>(
    value: &Option<f64>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match value {
        Some(v)
            if v.is_finite()
                && v.fract() == 0.0
                && *v >= i64::MIN as f64
                && *v <= i64::MAX as f64 =>
        {
            serializer.serialize_i64(*v as i64)
        }
        Some(v) => serializer.serialize_f64(*v),
        None => serializer.serialize_none(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchInput {
    pub keyword: String,
    pub page: Option<i64>,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    pub id: String,
    pub url: String,
    pub category_id: Option<String>,
    pub title: String,
    pub summary: String,
    pub price_text: Option<String>,
    #[serde(serialize_with = "serialize_opt_number")]
    pub price: Option<f64>,
    #[serde(serialize_with = "serialize_opt_number")]
    pub original_price: Option<f64>,
    pub want_text: Option<String>,
    pub location: Option<String>,
    pub seller_labels: Vec<String>,
    pub image_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub keyword: String,
    pub page: i64,
    pub page_size: i64,
    pub total_pages: Option<i64>,
    pub count: usize,
    pub items: Vec<SearchItem>,
}

#[derive(Debug, Clone, Default)]
pub struct ItemInput {
    pub id_or_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SellerDetail {
    pub id: Option<String>,
    pub name: Option<String>,
    pub url: Option<String>,
    pub location: Option<String>,
    pub last_active: Option<String>,
    pub account_age: Option<String>,
    pub sold_text: Option<String>,
    pub rating_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemAttribute {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    pub id: String,
    pub url: String,
    pub title: String,
    pub description: String,
    pub price_text: Option<String>,
    #[serde(serialize_with = "serialize_opt_number")]
    pub price_min: Option<f64>,
    #[serde(serialize_with = "serialize_opt_number")]
    pub price_max: Option<f64>,
    pub shipping_text: Option<String>,
    pub promotions: Vec<String>,
    pub services: Vec<String>,
    pub want_text: Option<String>,
    pub view_text: Option<String>,
    pub seller: SellerDetail,
    pub attributes: Vec<ItemAttribute>,
    pub images: Vec<String>,
    pub fetched_at: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ItemImagesInput {
    pub id_or_url: String,
    pub indexes: Option<Vec<i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemImageContent {
    pub index: usize,
    pub url: String,
    pub mime_type: String,
    pub data: String,
    pub byte_length: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemImagesResult {
    pub id: String,
    pub total_images: usize,
    pub count: usize,
    pub images: Vec<ItemImageContent>,
}

#[derive(Debug, Clone, Default)]
pub struct ChatInput {
    pub id_or_url: String,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct ChatReadOptions {
    pub page_label: Option<String>,
    pub conversation_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct SendChatMessageInput {
    pub id_or_url: String,
    pub text: String,
    pub confirm: bool,
}

#[async_trait]
pub trait XianyuToolService: Send + Sync {
    async fn search(&self, input: SearchInput) -> XResult<SearchResult>;
    async fn get_item(&self, input: ItemInput) -> XResult<ItemDetail>;
    async fn get_skus(&self, input: ItemInput) -> XResult<ItemSkuResult>;
    async fn get_item_images(&self, input: ItemImagesInput) -> XResult<ItemImagesResult>;
    async fn get_chat(&self, input: ChatInput, options: ChatReadOptions)
        -> XResult<ItemChatResult>;
    async fn send_chat_message(
        &self,
        input: SendChatMessageInput,
    ) -> XResult<SendChatMessageResult>;
    async fn get_login_qr(&self, input: LoginQrInput) -> XResult<LoginQrOutput>;
    async fn get_login_status(&self, input: LoginStatusInput) -> XResult<LoginStatusResult>;
    async fn get_login_state(&self) -> XResult<LoginStateResult>;
    async fn logout_login(&self) -> XResult<LogoutResult>;

    fn supports_health_check(&self) -> bool {
        false
    }

    async fn check_health(&self) -> Result<(), String> {
        Ok(())
    }
}

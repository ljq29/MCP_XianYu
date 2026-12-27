use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use super::types::SearchItem;

pub const XIANYU_ORIGIN: &str = "https://www.goofish.com";
pub const MAX_SEARCH_PAGE: i64 = 50;

const JS_WS_CLASS: &str = r"[\t\n\x0B\x0C\r \x{00A0}\x{1680}\x{2000}-\x{200A}\x{2028}\x{2029}\x{202F}\x{205F}\x{3000}\x{FEFF}]";

pub(crate) fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

pub(crate) fn trim_js(value: &str) -> &str {
    value.trim_matches(is_js_whitespace)
}

fn remove_js_whitespace(value: &str) -> String {
    value.chars().filter(|c| !is_js_whitespace(*c)).collect()
}

pub(crate) mod de {
    use serde::{Deserialize, Deserializer};
    use serde_json::Value;

    pub fn lossy_string<'de, D>(deserializer: D) -> Result<String, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        })
    }

    pub fn opt_string<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::String(s) => Some(s),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        })
    }

    pub fn value_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::Bool(b) => b,
            Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
            Value::String(s) => !s.is_empty(),
            _ => false,
        })
    }

    pub fn value_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::Number(n) => n
                .as_i64()
                .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))
                .unwrap_or(0),
            Value::String(s) => s.trim().parse::<i64>().unwrap_or(0),
            _ => 0,
        })
    }

    pub fn opt_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::Number(n) => n.as_i64().or_else(|| {
                n.as_f64()
                    .filter(|f| f.is_finite() && f.fract() == 0.0)
                    .map(|f| f as i64)
            }),
            Value::String(s) => s.trim().parse::<i64>().ok(),
            _ => None,
        })
    }

    pub fn string_vec<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
    where
        D: Deserializer<'de>,
    {
        Ok(match Value::deserialize(deserializer)? {
            Value::Array(items) => items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchBrowserInput {
    pub keyword: String,
    pub page: i64,
    pub limit: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSearchPrice {
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub sign: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub number: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub decimal: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSearchNote {
    #[serde(default, deserialize_with = "crate::xianyu::search::de::lossy_string")]
    pub text: String,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::value_bool")]
    pub strike_through: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSearchCard {
    #[serde(default, deserialize_with = "crate::xianyu::search::de::lossy_string")]
    pub href: String,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub title_attr: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub title_text: Option<String>,
    #[serde(default, deserialize_with = "de_raw_search_price")]
    pub price: Option<RawSearchPrice>,
    #[serde(default, deserialize_with = "de_vec_raw_search_note")]
    pub notes: Vec<RawSearchNote>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub seller_text: Option<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::string_vec")]
    pub seller_labels: Vec<String>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_string")]
    pub image_src: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSearchPage {
    #[serde(default, deserialize_with = "crate::xianyu::search::de::lossy_string")]
    pub status: String,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::value_i64")]
    pub requested_page: i64,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::value_i64")]
    pub reached_page: i64,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::opt_i64")]
    pub total_pages: Option<i64>,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::value_bool")]
    pub no_results: bool,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::value_bool")]
    pub page_out_of_range: bool,
    #[serde(default, deserialize_with = "de_vec_raw_search_card")]
    pub cards: Vec<RawSearchCard>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawSearchBlocked {
    #[serde(default, deserialize_with = "crate::xianyu::search::de::lossy_string")]
    pub status: String,
    #[serde(default, deserialize_with = "crate::xianyu::search::de::lossy_string")]
    pub reason: String,
}

fn de_raw_search_price<'de, D>(deserializer: D) -> Result<Option<RawSearchPrice>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Object(_) => serde_json::from_value::<RawSearchPrice>(value).ok(),
        _ => None,
    })
}

fn de_vec_raw_search_note<'de, D>(deserializer: D) -> Result<Vec<RawSearchNote>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| {
                if item.is_object() {
                    serde_json::from_value::<RawSearchNote>(item).ok()
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    })
}

fn de_vec_raw_search_card<'de, D>(deserializer: D) -> Result<Vec<RawSearchCard>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| {
                if item.is_object() {
                    serde_json::from_value::<RawSearchCard>(item).ok()
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct PriceRange {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchIndicator {
    pub page: i64,
    pub total_pages: i64,
}

pub fn normalize_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut pending_space = false;
    for c in value.chars() {
        if is_js_whitespace(c) {
            pending_space = true;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    out
}

pub fn normalize_value_text(value: &Value) -> String {
    match value.as_str() {
        Some(s) => normalize_text(s),
        None => String::new(),
    }
}

pub fn unique_strings(values: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for value in values {
        if value.is_empty() || seen.contains(value) {
            continue;
        }
        seen.insert(value.clone());
        result.push(value.clone());
    }
    result
}

pub fn encode_uri_component(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if keep {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

pub fn build_search_url(keyword: &str) -> String {
    format!(
        "{}/search?q={}",
        XIANYU_ORIGIN,
        encode_uri_component(keyword)
    )
}

pub fn canonical_item_url(id: &str) -> String {
    format!("{}/item?id={}", XIANYU_ORIGIN, encode_uri_component(id))
}

fn is_item_id_digits(value: &str) -> bool {
    !value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit())
}

fn item_path_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/(?:item|item\.htm)/([0-9]+)").unwrap())
}

fn loose_item_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?:^|[?&])id=([0-9]{1,20})(?:[&#]|$)").unwrap())
}

pub fn extract_item_id(value: &str) -> Option<String> {
    let trimmed = trim_js(value);
    if trimmed.is_empty() {
        return None;
    }
    if is_item_id_digits(trimmed) {
        return Some(trimmed.to_string());
    }

    let absolute = match trimmed.strip_prefix("//") {
        Some(rest) => format!("https://{}", rest),
        None => trimmed.to_string(),
    };
    if let Ok(base) = Url::parse(XIANYU_ORIGIN) {
        if let Ok(url) = Url::options().base_url(Some(&base)).parse(&absolute) {
            if let Some(from_query) = url
                .query_pairs()
                .find(|(key, _)| key == "id")
                .map(|(_, value)| value.into_owned())
            {
                if is_item_id_digits(&from_query) {
                    return Some(from_query);
                }
            }
            if let Some(captures) = item_path_regex().captures(url.path()) {
                if let Some(found) = captures.get(1) {
                    return Some(found.as_str().to_string());
                }
            }
        }
    }

    loose_item_id_regex()
        .captures(trimmed)
        .and_then(|captures| captures.get(1).map(|m| m.as_str().to_string()))
}

pub fn read_query_param(href: &str, name: &str) -> Option<String> {
    let absolute = match href.strip_prefix("//") {
        Some(rest) => format!("https://{}", rest),
        None => href.to_string(),
    };
    let base = Url::parse(XIANYU_ORIGIN).ok()?;
    let url = Url::options().base_url(Some(&base)).parse(&absolute).ok()?;
    let value = url
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())?;
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

pub fn normalize_image_url(value: Option<&str>) -> Option<String> {
    let value = value?;
    let trimmed = trim_js(value);
    if trimmed.is_empty() || trimmed.starts_with("data:") {
        return None;
    }

    let absolute = match trimmed.strip_prefix("//") {
        Some(rest) => format!("https://{}", rest),
        None => trimmed.to_string(),
    };
    let base = Url::parse(XIANYU_ORIGIN).ok()?;
    let mut url = Url::options().base_url(Some(&base)).parse(&absolute).ok()?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    if let Some(host) = url.host_str() {
        if host.ends_with("alicdn.com") {
            let _ = url.set_scheme("https");
        }
    }
    url.set_fragment(None);
    url.set_query(None);
    Some(url.as_str().to_string())
}

pub fn is_item_image_url(url: &str) -> bool {
    let parsed = match Url::parse(url) {
        Ok(parsed) => parsed,
        Err(_) => return false,
    };
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return false;
    }
    let host = match parsed.host_str() {
        Some(host) => host,
        None => return false,
    };
    if !(host == "alicdn.com" || host.ends_with(".alicdn.com")) {
        return false;
    }
    let path = parsed.path();
    if !path.contains("/bao/uploaded/") {
        return false;
    }
    if path.contains("/imgextra/") || path.contains("/tps/") {
        return false;
    }
    if path.contains("-2-tps-") {
        return false;
    }
    if path.contains("!!0-fleamarket.")
        || path.contains("!!0-mtopupload.")
        || path.contains("!!0-mytaobao.")
    {
        return false;
    }
    true
}

pub fn search_image_url(value: Option<&str>) -> Option<String> {
    let normalized = normalize_image_url(value)?;
    if !is_item_image_url(&normalized) {
        return None;
    }
    Some(normalized)
}

pub fn format_price_text(
    sign: Option<&str>,
    number: Option<&str>,
    decimal: Option<&str>,
) -> Option<String> {
    let number = normalize_text(number.unwrap_or(""));
    let number = number
        .strip_prefix('¥')
        .or_else(|| number.strip_prefix('￥'))
        .unwrap_or(&number)
        .to_string();
    if number.is_empty() {
        return None;
    }
    let mut decimal = normalize_text(decimal.unwrap_or(""));
    if !decimal.is_empty() && !decimal.starts_with('.') {
        decimal = format!(".{}", decimal);
    }
    let sign = normalize_text(sign.unwrap_or(""));
    let raw = remove_js_whitespace(&format!("{}{}{}", sign, number, decimal));
    if !raw.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(normalize_currency(&raw))
}

pub fn normalize_currency(text: &str) -> String {
    let replaced: String = text
        .chars()
        .map(|c| if c == '￥' { '¥' } else { c })
        .collect();
    let trimmed = trim_js(&replaced);
    if trimmed.starts_with('¥') || trimmed.starts_with('$') {
        trimmed.to_string()
    } else {
        format!("¥{}", trimmed)
    }
}

fn price_number_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!(r"([0-9]+(?:\.[0-9]+)?){}*(万)?", JS_WS_CLASS)).unwrap())
}

fn range_separator_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(&format!(
            r"[0-9]{}*(?:-|~|～|至|到){}*¥?{}*[0-9]",
            JS_WS_CLASS, JS_WS_CLASS, JS_WS_CLASS
        ))
        .unwrap()
    })
}

pub fn parse_price_range(text: Option<&str>) -> PriceRange {
    let text = match text {
        Some(text) if !trim_js(text).is_empty() => text,
        _ => {
            return PriceRange {
                min: None,
                max: None,
            }
        }
    };

    let normalized = text.replace(',', "").replace('￥', "¥");
    let mut numbers: Vec<f64> = Vec::new();
    for captures in price_number_regex().captures_iter(&normalized) {
        let base = match captures.get(1).and_then(|m| m.as_str().parse::<f64>().ok()) {
            Some(value) => value,
            None => continue,
        };
        if base.is_finite() {
            let value = if captures.get(2).is_some() {
                base * 10_000.0
            } else {
                base
            };
            numbers.push(value);
        }
    }

    if numbers.is_empty() {
        return PriceRange {
            min: None,
            max: None,
        };
    }
    let has_range_separator = range_separator_regex().is_match(&normalized);
    if numbers.len() >= 2 && has_range_separator {
        PriceRange {
            min: Some(numbers[0]),
            max: Some(numbers[1]),
        }
    } else {
        PriceRange {
            min: Some(numbers[0]),
            max: Some(numbers[0]),
        }
    }
}

fn search_indicator_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^([0-9]+) */ *([0-9]+)$").unwrap())
}

pub fn parse_search_indicator(text: Option<&str>) -> Option<SearchIndicator> {
    let normalized = normalize_text(text.unwrap_or(""));
    let captures = search_indicator_regex().captures(&normalized)?;
    let page = captures.get(1)?.as_str().parse::<i64>().ok()?;
    let total_pages = captures.get(2)?.as_str().parse::<i64>().ok()?;
    if page < 1 || total_pages < 1 {
        return None;
    }
    Some(SearchIndicator { page, total_pages })
}

fn original_price_note_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[¥￥] *[0-9,.]+$").unwrap())
}

pub fn parse_search_cards(cards: &[RawSearchCard]) -> Vec<SearchItem> {
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();

    for card in cards {
        let id = match extract_item_id(&card.href) {
            Some(id) => id,
            None => continue,
        };
        if !seen.insert(id.clone()) {
            continue;
        }

        let price_text = match &card.price {
            Some(price) => {
                let formatted = format_price_text(
                    price.sign.as_deref(),
                    price.number.as_deref(),
                    price.decimal.as_deref(),
                );
                formatted.or_else(|| {
                    price
                        .text
                        .as_deref()
                        .filter(|text| !text.is_empty())
                        .map(|text| normalize_currency(&remove_js_whitespace(text)))
                })
            }
            None => None,
        };
        let price = parse_price_range(price_text.as_deref()).min;

        let notes: Vec<&RawSearchNote> = card
            .notes
            .iter()
            .filter(|note| !normalize_text(&note.text).is_empty())
            .collect();
        let want_text = notes
            .iter()
            .find(|note| note.text.contains("想要"))
            .map(|note| note.text.clone());
        let original_text = notes
            .iter()
            .find(|note| {
                let normalized = normalize_text(&note.text);
                original_price_note_regex().is_match(&normalized) || normalized.starts_with("原价")
            })
            .map(|note| note.text.clone());
        let original_price = parse_price_range(original_text.as_deref()).min;

        let title_attr = normalize_text(card.title_attr.as_deref().unwrap_or(""));
        let title_text = normalize_text(card.title_text.as_deref().unwrap_or(""));
        let title = if !title_attr.is_empty() {
            title_attr
        } else {
            title_text.clone()
        };
        let summary = if !title_text.is_empty() {
            title_text
        } else {
            title.clone()
        };

        let location_text = normalize_text(card.seller_text.as_deref().unwrap_or(""));
        let location = if location_text.is_empty() {
            None
        } else {
            Some(location_text)
        };
        let labels: Vec<String> = card
            .seller_labels
            .iter()
            .map(|label| normalize_text(label))
            .collect();

        items.push(SearchItem {
            id: id.clone(),
            url: canonical_item_url(&id),
            category_id: read_query_param(&card.href, "categoryId"),
            title,
            summary,
            price_text,
            price,
            original_price,
            want_text: want_text.map(|text| normalize_text(&text)),
            location,
            seller_labels: unique_strings(&labels),
            image_url: search_image_url(card.image_src.as_deref()),
        });
    }

    items
}

pub fn parse_search_cards_from_value(cards_value: &Value) -> Result<Vec<SearchItem>, String> {
    let array = cards_value
        .as_array()
        .ok_or_else(|| "search cards must be an array".to_string())?;
    let mut cards = Vec::with_capacity(array.len());
    for value in array {
        if !value.is_object() {
            continue;
        }
        if let Ok(card) = serde_json::from_value::<RawSearchCard>(value.clone()) {
            cards.push(card);
        }
    }
    Ok(parse_search_cards(&cards))
}

pub fn parse_search_items_from_value(cards_value: &Value) -> Result<Vec<SearchItem>, String> {
    parse_search_cards_from_value(cards_value)
}

const SEARCH_SCRIPT_PREFIX: &str = r####"
const INPUT = "####;

const SEARCH_SCRIPT_SUFFIX: &str = r####";
const page = await getPage("p1");

const RESULT_SELECTOR = 'div[class*="search-container--"] > div[class*="feeds-list-container--"]';
const CARD_SELECTOR = 'a[href*="/item?id="]';
const INDICATOR_SELECTOR = '[class*="search-page-tiny-page--"]';
const NEXT_CONTAINER_SELECTOR = 'div[class*="search-page-tiny-container--"]';
const NEXT_ARROW_SELECTOR = 'div[class*="search-page-tiny-container--"] button:last-child [class*="search-page-tiny-arrow-right--"]';
const BLOCKED_PATTERN = /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/;

const searchUrl = "https://www.goofish.com/search?q=" + encodeURIComponent(INPUT.keyword);
try {
  await page.goto(searchUrl, { timeout: 45000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

await page.waitForFunction((args) => {
  const list = document.querySelector(args.resultSelector);
  const hasCards = !!(list && list.querySelector(args.cardSelector));
  const empty = !!document.querySelector('[class*="empty-feed-container--"]');
  const body = document.body ? document.body.innerText || "" : "";
  return hasCards || empty || /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(body);
}, { resultSelector: RESULT_SELECTOR, cardSelector: CARD_SELECTOR }, { timeout: 30000 });

async function readPage() {
  return page.evaluate((args) => {
    const resultSelector = args.resultSelector;
    const cardSelector = args.cardSelector;
    const indicatorSelector = args.indicatorSelector;

    const clean = (value) => (value == null ? "" : String(value)).replace(/\s+/g, " ").trim();
    const classHas = (element, prefix) => {
      if (!element || !element.classList) {
        return false;
      }
      for (const name of element.classList) {
        if (name.indexOf(prefix) === 0) {
          return true;
        }
      }
      return false;
    };
    const pick = (root, prefix) => {
      if (!root) {
        return null;
      }
      const nodes = root.querySelectorAll('[class*="' + prefix + '"]');
      for (const node of nodes) {
        if (classHas(node, prefix)) {
          return node;
        }
      }
      return null;
    };
    const leafTexts = (root, selector) => {
      const values = [];
      if (!root) {
        return values;
      }
      for (const node of root.querySelectorAll(selector)) {
        if (node.children.length !== 0) {
          continue;
        }
        const value = clean(node.textContent);
        if (value !== "") {
          values.push({ node: node, text: value });
        }
      }
      return values;
    };

    const list = document.querySelector(resultSelector);
    const body = document.body ? document.body.innerText || "" : "";
    const indicatorEl = document.querySelector(indicatorSelector);
    const indicator = clean(indicatorEl ? indicatorEl.textContent : "");
    const indicatorMatch = /^(\d+)\s*\/\s*(\d+)$/.exec(indicator);
    const emptyContainer = document.querySelector('[class*="empty-feed-container--"]');
    const noResults = !!emptyContainer || /没有找到你想要的宝贝/.test(body);

    const cards = [];
    if (list) {
      for (const anchor of list.querySelectorAll(cardSelector)) {
        const row1 = pick(anchor, "row1-wrap-title--");
        const mainTitle = pick(anchor, "main-title--");
        const priceWrap = pick(anchor, "price-wrap--");
        const notes = [];
        for (const entry of leafTexts(anchor, '[class*="price-desc--"] *')) {
          let strikeThrough = false;
          try {
            strikeThrough = window.getComputedStyle(entry.node).textDecorationLine.indexOf("line-through") !== -1;
          } catch (error) {
            strikeThrough = false;
          }
          notes.push({
            text: entry.text,
            title: entry.node.getAttribute("title"),
            strikeThrough: strikeThrough,
          });
        }
        const sellerEl = pick(anchor, "seller-text-wrap--");
        const labels = [];
        for (const entry of leafTexts(anchor, '[class*="credit-container--"] *')) {
          labels.push(clean(entry.node.getAttribute("title")) || entry.text);
        }
        const image = pick(anchor, "feeds-image--");
        const sign = priceWrap ? pick(priceWrap, "sign--") : null;
        const number = priceWrap ? pick(priceWrap, "number--") : null;
        const decimal = priceWrap ? pick(priceWrap, "decimal--") : null;
        cards.push({
          href: anchor.getAttribute("href") || "",
          titleAttr: row1 ? row1.getAttribute("title") : null,
          titleText: clean(row1 ? row1.textContent : mainTitle ? mainTitle.textContent : ""),
          price: priceWrap
            ? {
                sign: clean(sign ? sign.textContent : ""),
                number: clean(number ? number.textContent : ""),
                decimal: clean(decimal ? decimal.textContent : ""),
                text: clean(priceWrap.textContent),
              }
            : null,
          notes: notes,
          sellerText: sellerEl ? clean(sellerEl.getAttribute("title")) || clean(sellerEl.textContent) : null,
          sellerLabels: labels,
          imageSrc: image ? image.getAttribute("src") : null,
        });
      }
    }

    const blocked =
      (!list || cards.length === 0) && /请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(body)
        ? "login or verification required"
        : null;

    return {
      indicator: indicator,
      pageNumber: indicatorMatch ? Number(indicatorMatch[1]) : null,
      totalPages: indicatorMatch ? Number(indicatorMatch[2]) : null,
      noResults: noResults,
      blocked: blocked,
      cards: cards,
    };
  }, {
    resultSelector: RESULT_SELECTOR,
    cardSelector: CARD_SELECTOR,
    indicatorSelector: INDICATOR_SELECTOR,
  });
}

async function clickNext(target) {
  const availability = await page.evaluate((args) => {
    const container = document.querySelector(args.containerSelector);
    const buttons = container ? container.querySelectorAll("button") : [];
    const right = buttons.length > 0 ? buttons[buttons.length - 1] : null;
    const arrow = document.querySelector(args.arrowSelector);
    const list = document.querySelector(args.resultSelector);
    const first = list ? list.querySelector(args.cardSelector) : null;
    return {
      hasArrow: !!arrow,
      disabled: right ? !!right.disabled : true,
      prevHref: first ? first.getAttribute("href") : null,
    };
  }, {
    containerSelector: NEXT_CONTAINER_SELECTOR,
    arrowSelector: NEXT_ARROW_SELECTOR,
    resultSelector: RESULT_SELECTOR,
    cardSelector: CARD_SELECTOR,
  });

  if (!availability.hasArrow || availability.disabled) {
    return false;
  }

  await page.click(NEXT_ARROW_SELECTOR, { timeout: 10000 });

  try {
    await page.waitForFunction((args) => {
      const indicatorEl = document.querySelector(args.indicatorSelector);
      const raw = indicatorEl && indicatorEl.textContent ? indicatorEl.textContent.replace(/\s+/g, " ").trim() : "";
      const match = /^(\d+)\s*\/\s*(\d+)$/.exec(raw);
      const list = document.querySelector(args.resultSelector);
      const count = list ? list.querySelectorAll(args.cardSelector).length : 0;
      const first = list ? list.querySelector(args.cardSelector) : null;
      const firstHref = first ? first.getAttribute("href") : null;
      return !!match && Number(match[1]) === args.target && count > 0 && !!firstHref && firstHref !== args.prevHref;
    }, {
      target: target,
      prevHref: availability.prevHref,
      resultSelector: RESULT_SELECTOR,
      cardSelector: CARD_SELECTOR,
      indicatorSelector: INDICATOR_SELECTOR,
    }, { timeout: 20000 });
    return true;
  } catch (error) {
    const after = await readPage();
    if (after.pageNumber === null || after.pageNumber !== target) {
      return false;
    }
    if (after.cards.length > 0) {
      return true;
    }
    throw error;
  }
}

async function loadLazyImages() {
  const bounds = await page.evaluate((args) => {
    const list = document.querySelector(args.resultSelector);
    if (!list) {
      return { bottom: 0, viewport: window.innerHeight };
    }
    const rect = list.getBoundingClientRect();
    return { bottom: rect.bottom + window.scrollY, viewport: window.innerHeight };
  }, { resultSelector: RESULT_SELECTOR });

  if (bounds.bottom <= 0) {
    return;
  }

  const step = Math.max(300, Math.floor(bounds.viewport * 0.75));
  for (let y = 0; y <= bounds.bottom; y += step) {
    await page.evaluate((top) => window.scrollTo(0, top), y);
    try {
      await page.waitForFunction((args) => {
        const list = document.querySelector(args.resultSelector);
        if (!list) {
          return true;
        }
        for (const image of list.querySelectorAll('img[class*="feeds-image--"]')) {
          const rect = image.getBoundingClientRect();
          if (rect.bottom <= 0 || rect.top >= window.innerHeight) {
            continue;
          }
          const src = image.getAttribute("src") || "";
          if (src.indexOf("bao/uploaded") === -1) {
            return false;
          }
        }
        return true;
      }, { resultSelector: RESULT_SELECTOR }, { timeout: 1500 });
    } catch (error) {
      const message = error && error.message ? String(error.message) : String(error);
      if (!/timed?\s*out|timeout/i.test(message)) {
        throw error;
      }
    }
  }

  await page.evaluate(() => window.scrollTo(0, 0));
}

let state = await readPage();
if (state.blocked) {
  return { status: "blocked", reason: state.blocked };
}
if (state.noResults) {
  const pageNumber = state.pageNumber === null ? 1 : state.pageNumber;
  return {
    status: "ok",
    requestedPage: INPUT.page,
    reachedPage: pageNumber,
    totalPages: state.totalPages,
    noResults: true,
    pageOutOfRange: false,
    cards: [],
  };
}

let currentPage = state.pageNumber === null ? 1 : state.pageNumber;
let totalPages = state.totalPages;

if (INPUT.page > 1) {
  if (totalPages !== null && INPUT.page > totalPages) {
    return {
      status: "ok",
      requestedPage: INPUT.page,
      reachedPage: currentPage,
      totalPages: totalPages,
      noResults: false,
      pageOutOfRange: true,
      cards: [],
    };
  }
  while (currentPage < INPUT.page) {
    const advanced = await clickNext(currentPage + 1);
    if (!advanced) {
      return {
        status: "ok",
        requestedPage: INPUT.page,
        reachedPage: currentPage,
        totalPages: totalPages,
        noResults: false,
        pageOutOfRange: true,
        cards: [],
      };
    }
    currentPage += 1;
  }
}

await loadLazyImages();
state = await readPage();
if (state.blocked) {
  return { status: "blocked", reason: state.blocked };
}
const cards = state.cards.slice();
totalPages = state.totalPages === null ? totalPages : state.totalPages;

return {
  status: "ok",
  requestedPage: INPUT.page,
  reachedPage: currentPage,
  totalPages: totalPages,
  noResults: false,
  pageOutOfRange: false,
  cards: cards.slice(0, INPUT.limit),
};
"####;

pub fn build_search_script(input: &SearchBrowserInput) -> String {
    let input_json = serde_json::to_string(input).unwrap_or_else(|_| "{}".to_string());
    let mut script = String::with_capacity(
        SEARCH_SCRIPT_PREFIX.len() + input_json.len() + SEARCH_SCRIPT_SUFFIX.len(),
    );
    script.push_str(SEARCH_SCRIPT_PREFIX);
    script.push_str(&input_json);
    script.push_str(SEARCH_SCRIPT_SUFFIX);
    script
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn raw_price(sign: &str, number: &str, decimal: &str, text: &str) -> RawSearchPrice {
        RawSearchPrice {
            sign: Some(sign.to_string()),
            number: Some(number.to_string()),
            decimal: Some(decimal.to_string()),
            text: Some(text.to_string()),
        }
    }

    fn card() -> RawSearchCard {
        RawSearchCard {
            href: "https://www.goofish.com/item?id=1105734147730&categoryId=126862528".to_string(),
            title_attr: Some("vivo iQOO 11 Pro 12G+256G 传奇版".to_string()),
            title_text: Some("vivo iQOO 11 Pro 12G+256G 传奇版".to_string()),
            price: Some(raw_price("¥", "699", "", "¥699")),
            notes: vec![RawSearchNote {
                text: "2人想要".to_string(),
                title: Some("2人想要".to_string()),
                strike_through: false,
            }],
            seller_text: Some("广东".to_string()),
            seller_labels: vec!["卖家信用极好".to_string()],
            image_src: Some(
                "//img.alicdn.com/bao/uploaded/i4/1076414126/O1CN01dr3hyt3irxI2BxV2_!!4611686018427381422-0-xy_item.jpg_450x10000Q90.jpg_.webp"
                    .to_string(),
            ),
        }
    }

    #[test]
    fn extract_item_id_accepts_ids_item_urls_and_mobile_urls() {
        assert_eq!(
            extract_item_id("1105734147730"),
            Some("1105734147730".to_string())
        );
        assert_eq!(
            extract_item_id("https://www.goofish.com/item?id=1105734147730&categoryId=1"),
            Some("1105734147730".to_string())
        );
        assert_eq!(
            extract_item_id("https://m.goofish.com/item?id=1105734147730"),
            Some("1105734147730".to_string())
        );
        assert_eq!(
            extract_item_id("  https://www.goofish.com/item?id=42  "),
            Some("42".to_string())
        );
        assert_eq!(extract_item_id("https://www.goofish.com/item?id=abc"), None);
        assert_eq!(extract_item_id("not an item"), None);
        assert_eq!(extract_item_id(""), None);
    }

    #[test]
    fn extract_item_id_handles_path_urls_and_query_encoding() {
        assert_eq!(
            extract_item_id("https://www.goofish.com/item/123456"),
            Some("123456".to_string())
        );
        assert_eq!(
            extract_item_id("https://www.goofish.com/item.htm/9988?x=1"),
            Some("9988".to_string())
        );
        assert_eq!(
            extract_item_id("//www.goofish.com/item?id=555"),
            Some("555".to_string())
        );
        assert_eq!(
            extract_item_id("https://www.goofish.com/item?id=123abc&id=456"),
            Some("456".to_string())
        );
        assert_eq!(
            extract_item_id("https://www.goofish.com/item?id=123456789012345678901"),
            None
        );
    }

    #[test]
    fn build_search_url_and_canonical_item_url_produce_stable_urls() {
        assert_eq!(
            build_search_url("机械键盘 87键"),
            "https://www.goofish.com/search?q=%E6%9C%BA%E6%A2%B0%E9%94%AE%E7%9B%98%2087%E9%94%AE"
        );
        assert_eq!(
            canonical_item_url("1105734147730"),
            "https://www.goofish.com/item?id=1105734147730"
        );
        assert_eq!(encode_uri_component("a b-c_d.e!~*'()"), "a%20b-c_d.e!~*'()");
    }

    #[test]
    fn price_text_formats_sign_integer_and_decimal_parts() {
        assert_eq!(
            format_price_text(Some("¥"), Some("699"), Some("")),
            Some("¥699".to_string())
        );
        assert_eq!(
            format_price_text(Some("¥"), Some("1"), Some(".68")),
            Some("¥1.68".to_string())
        );
        assert_eq!(
            format_price_text(Some("￥"), Some("9"), Some("99")),
            Some("¥9.99".to_string())
        );
        assert_eq!(
            format_price_text(Some(""), Some("1 .68"), Some("")),
            Some("¥1.68".to_string())
        );
        assert_eq!(
            format_price_text(Some("¥"), Some("¥699"), Some("")),
            Some("¥699".to_string())
        );
        assert_eq!(format_price_text(Some("¥"), Some(""), Some("")), None);
        assert_eq!(format_price_text(None, None, None), None);
    }

    #[test]
    fn parse_price_range_handles_single_prices_ranges_and_wan() {
        assert_eq!(
            parse_price_range(Some("¥170")),
            PriceRange {
                min: Some(170.0),
                max: Some(170.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("¥1,299.00")),
            PriceRange {
                min: Some(1299.0),
                max: Some(1299.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("¥100-200")),
            PriceRange {
                min: Some(100.0),
                max: Some(200.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("¥100~200")),
            PriceRange {
                min: Some(100.0),
                max: Some(200.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("¥1.2万")),
            PriceRange {
                min: Some(12000.0),
                max: Some(12000.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("¥170 原价¥400")),
            PriceRange {
                min: Some(170.0),
                max: Some(170.0)
            }
        );
        assert_eq!(
            parse_price_range(Some("面议")),
            PriceRange {
                min: None,
                max: None
            }
        );
        assert_eq!(
            parse_price_range(Some("")),
            PriceRange {
                min: None,
                max: None
            }
        );
    }

    #[test]
    fn parse_search_indicator_reads_the_pagination_label() {
        assert_eq!(
            parse_search_indicator(Some("2/50")),
            Some(SearchIndicator {
                page: 2,
                total_pages: 50
            })
        );
        assert_eq!(
            parse_search_indicator(Some(" 1 / 3 ")),
            Some(SearchIndicator {
                page: 1,
                total_pages: 3
            })
        );
        assert_eq!(parse_search_indicator(Some("")), None);
        assert_eq!(parse_search_indicator(Some("1 of 50")), None);
    }

    #[test]
    fn image_helpers_normalize_urls_and_drop_interface_icons() {
        assert_eq!(
            normalize_image_url(Some(
                "//img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_220x10000Q90.jpg_.webp"
            )),
            Some(
                "https://img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_220x10000Q90.jpg_.webp"
                    .to_string()
            )
        );
        assert_eq!(normalize_image_url(Some("data:image/png;base64,abc")), None);
        assert!(is_item_image_url(
            "https://img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_Q90.jpg_.webp"
        ));
        assert!(!is_item_image_url(
            "https://img.alicdn.com/bao/uploaded/i4/abc_!!0-fleamarket.jpg_110x10000Q90.jpg_.webp"
        ));
        assert!(!is_item_image_url(
            "https://gw.alicdn.com/imgextra/i1/abc-2-tps-84-60.png"
        ));
        assert_eq!(
            search_image_url(Some(
                "https://img.alicdn.com/imgextra/i4/O1CN01CYtPWu1MUBqQAUK9D_!!6000000001437-2-tps-2-2.png"
            )),
            None
        );
    }

    #[test]
    fn parse_search_cards_maps_card_fields_and_removes_duplicates() {
        let mut decimal_card = card();
        decimal_card.href =
            "https://www.goofish.com/item?id=1081419381405&categoryId=0".to_string();
        decimal_card.title_attr = Some("全套数学综艺视频，假期小学生提升思维必备！".to_string());
        decimal_card.title_text = Some("全套数学综艺视频，假期小学生提升思维必备！".to_string());
        decimal_card.price = Some(raw_price("¥", "1", ".30", "¥1.30"));
        decimal_card.notes = vec![RawSearchNote {
            text: "¥199".to_string(),
            title: Some("¥199".to_string()),
            strike_through: true,
        }];
        decimal_card.seller_text = None;
        decimal_card.seller_labels = vec![];
        decimal_card.image_src =
            Some("https://gw.alicdn.com/imgextra/i4/placeholder-2-tps-2-2.png".to_string());

        let items = parse_search_cards(&[card(), decimal_card, card()]);
        assert_eq!(items.len(), 2);

        let first = &items[0];
        assert_eq!(first.id, "1105734147730");
        assert_eq!(first.url, "https://www.goofish.com/item?id=1105734147730");
        assert_eq!(first.category_id, Some("126862528".to_string()));
        assert_eq!(first.title, "vivo iQOO 11 Pro 12G+256G 传奇版");
        assert_eq!(first.summary, "vivo iQOO 11 Pro 12G+256G 传奇版");
        assert_eq!(first.price_text, Some("¥699".to_string()));
        assert_eq!(first.price, Some(699.0));
        assert_eq!(first.original_price, None);
        assert_eq!(first.want_text, Some("2人想要".to_string()));
        assert_eq!(first.location, Some("广东".to_string()));
        assert_eq!(first.seller_labels, vec!["卖家信用极好".to_string()]);
        assert_eq!(
            first.image_url,
            Some(
                "https://img.alicdn.com/bao/uploaded/i4/1076414126/O1CN01dr3hyt3irxI2BxV2_!!4611686018427381422-0-xy_item.jpg_450x10000Q90.jpg_.webp"
                    .to_string()
            )
        );

        let second = &items[1];
        assert_eq!(second.price_text, Some("¥1.30".to_string()));
        assert_eq!(second.price, Some(1.3));
        assert_eq!(second.original_price, Some(199.0));
        assert_eq!(second.location, None);
        assert_eq!(second.image_url, None);
        assert_eq!(second.category_id, Some("0".to_string()));
    }

    #[test]
    fn parse_search_cards_keeps_title_and_summary_even_when_only_one_source_exists() {
        let mut first = card();
        first.title_attr = None;
        first.title_text = Some("  折行标题\n第二行  ".to_string());
        let mut second = card();
        second.href = "https://www.goofish.com/item?id=777".to_string();
        second.title_attr = Some("  只有属性标题  ".to_string());
        second.title_text = None;

        let items = parse_search_cards(&[first, second]);
        assert_eq!(items[0].title, "折行标题 第二行");
        assert_eq!(items[0].summary, "折行标题 第二行");
        assert_eq!(items[1].title, "只有属性标题");
        assert_eq!(items[1].summary, "只有属性标题");
    }

    #[test]
    fn parse_search_cards_from_value_tolerates_missing_fields() {
        let value = json!([
            {
                "href": "https://www.goofish.com/item?id=1105734147730&categoryId=126862528",
                "titleAttr": "vivo iQOO 11 Pro 12G+256G 传奇版",
                "price": { "sign": "¥", "number": "699", "decimal": "", "text": "¥699" },
                "sellerText": "广东",
                "sellerLabels": ["卖家信用极好"],
                "imageSrc": "//img.alicdn.com/bao/uploaded/i4/abc-0-xy_item.jpg_Q90.jpg_.webp"
            },
            {
                "href": "https://www.goofish.com/item?id=777",
                "titleText": "  only text  ",
                "price": null,
                "notes": null,
                "sellerLabels": null
            },
            "not-an-object"
        ]);
        let items = parse_search_cards_from_value(&value).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "vivo iQOO 11 Pro 12G+256G 传奇版");
        assert_eq!(items[0].price, Some(699.0));
        assert_eq!(items[1].title, "only text");
        assert_eq!(items[1].price_text, None);
        assert_eq!(items[1].seller_labels, Vec::<String>::new());
        assert!(parse_search_cards_from_value(&json!({"not": "an array"})).is_err());
    }

    #[test]
    fn build_search_script_embeds_the_input_and_uses_the_p1_page() {
        let script = build_search_script(&SearchBrowserInput {
            keyword: "手机 \"x\" \\ ok".to_string(),
            page: 3,
            limit: 100,
        });
        assert!(script.contains("getPage(\"p1\")"));
        assert!(script.contains(
            "const INPUT = {\"keyword\":\"手机 \\\"x\\\" \\\\ ok\",\"page\":3,\"limit\":100};"
        ));
        assert!(script.contains("search-page-tiny-arrow-right--"));
        assert!(script.contains("empty-feed-container--"));
        assert!(!script.contains("${"));
    }

    #[test]
    fn build_search_script_only_reads_the_requested_page_and_slices_to_limit() {
        let script = build_search_script(&SearchBrowserInput {
            keyword: "手机".to_string(),
            page: 1,
            limit: 5,
        });
        assert!(!script.contains("cards.concat"));
        let forbidden = Regex::new(r"while\s*\(cards\.length\s*<\s*INPUT\.limit").unwrap();
        assert!(!forbidden.is_match(&script));
        assert!(script.contains("cards: cards.slice(0, INPUT.limit)"));
        assert_eq!(MAX_SEARCH_PAGE, 50);
    }

    #[test]
    fn build_search_script_matches_json_key_order() {
        let script = build_search_script(&SearchBrowserInput {
            keyword: "手机".to_string(),
            page: 2,
            limit: 20,
        });
        assert!(script.contains("const INPUT = {\"keyword\":\"手机\",\"page\":2,\"limit\":20};"));
    }
}

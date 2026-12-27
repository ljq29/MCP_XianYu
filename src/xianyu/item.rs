use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use url::Url;

use super::search::de;
use super::search::{
    canonical_item_url, format_price_text, is_item_image_url, normalize_image_url, normalize_text,
    parse_price_range, trim_js, unique_strings, XIANYU_ORIGIN,
};
use super::types::{ItemAttribute, ItemDetail, SellerDetail};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawItemPrice {
    #[serde(default, deserialize_with = "de::opt_string")]
    pub symbol: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub number: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub origin: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub shipping: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub fans: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawItemSeller {
    #[serde(default, deserialize_with = "de::opt_string")]
    pub url: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "de::string_vec")]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawItemAttribute {
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub name: String,
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawItemDetail {
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub status: String,
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub requested_id: String,
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub url: String,
    #[serde(default, deserialize_with = "de::lossy_string")]
    pub document_title: String,
    #[serde(default, deserialize_with = "opt_item_price")]
    pub price: Option<RawItemPrice>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub want_text: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub view_text: Option<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub description: Option<String>,
    #[serde(default, deserialize_with = "vec_item_attribute")]
    pub attributes: Vec<RawItemAttribute>,
    #[serde(default, deserialize_with = "opt_item_seller")]
    pub seller: Option<RawItemSeller>,
    #[serde(default, deserialize_with = "de::string_vec")]
    pub images: Vec<String>,
    #[serde(default, deserialize_with = "de::string_vec")]
    pub services: Vec<String>,
    #[serde(default, deserialize_with = "de::string_vec")]
    pub discounts: Vec<String>,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub direct_buy: Option<String>,
    #[serde(default, deserialize_with = "de::value_bool")]
    pub expand_clicked: bool,
    #[serde(default, deserialize_with = "de::opt_string")]
    pub expand_error: Option<String>,
}

fn opt_item_price<'de, D>(deserializer: D) -> Result<Option<RawItemPrice>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Object(_) => serde_json::from_value::<RawItemPrice>(value).ok(),
        _ => None,
    })
}

fn opt_item_seller<'de, D>(deserializer: D) -> Result<Option<RawItemSeller>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Object(_) => serde_json::from_value::<RawItemSeller>(value).ok(),
        _ => None,
    })
}

fn vec_item_attribute<'de, D>(deserializer: D) -> Result<Vec<RawItemAttribute>, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| {
                if item.is_object() {
                    serde_json::from_value::<RawItemAttribute>(item).ok()
                } else {
                    None
                }
            })
            .collect(),
        _ => Vec::new(),
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SellerLabelsClassification {
    pub location: Option<String>,
    pub last_active: Option<String>,
    pub account_age: Option<String>,
    pub sold_text: Option<String>,
    pub rating_text: Option<String>,
}

fn image_variant_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)_(?:([0-9]+)x([0-9]+))?(?:Q([0-9]+))?\.(?:jpe?g|png|webp)_\.webp$")
            .unwrap()
    })
}

pub fn select_item_images(urls: &[String]) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut best: HashMap<String, (String, f64, f64)> = HashMap::new();

    for raw in urls {
        let normalized = match normalize_image_url(Some(raw)) {
            Some(value) if is_item_image_url(&value) => value,
            _ => continue,
        };

        let (base, width, quality) = match image_variant_regex().captures(&normalized) {
            Some(captures) => {
                let whole = captures.get(0).unwrap();
                let base = normalized[..whole.start()].to_string();
                let width = captures
                    .get(1)
                    .and_then(|m| m.as_str().parse::<f64>().ok())
                    .unwrap_or(f64::INFINITY);
                let quality = captures
                    .get(3)
                    .and_then(|m| m.as_str().parse::<f64>().ok())
                    .unwrap_or(0.0);
                (base, width, quality)
            }
            None => (normalized.clone(), f64::INFINITY, 0.0),
        };

        match best.get(&base) {
            None => {
                best.insert(base.clone(), (normalized, width, quality));
                order.push(base);
            }
            Some((_, current_width, current_quality)) => {
                if width > *current_width || (width == *current_width && quality > *current_quality)
                {
                    best.insert(base, (normalized, width, quality));
                }
            }
        }
    }

    order
        .into_iter()
        .filter_map(|base| best.get(&base).map(|(url, _, _)| url.clone()))
        .filter(|url| !url.is_empty())
        .collect()
}

pub fn normalize_description(value: Option<&str>) -> Option<String> {
    let value = value?;

    let mut replaced = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            replaced.push('\n');
        } else {
            replaced.push(c);
        }
    }

    let lines: Vec<String> = replaced
        .split('\n')
        .map(|line| line.trim_end_matches([' ', '\t']).to_string())
        .collect();
    let mut normalized = lines.join("\n");

    let trimmed_len = normalized
        .trim_end_matches(super::search::is_js_whitespace)
        .len();
    normalized.truncate(trimmed_len);

    let toggle = if normalized.ends_with("展开") {
        Some("展开")
    } else if normalized.ends_with("收起") {
        Some("收起")
    } else {
        None
    };
    if let Some(toggle) = toggle {
        let before = &normalized[..normalized.len() - toggle.len()];
        let trimmed_before = before.trim_end_matches(super::search::is_js_whitespace);
        let ws_start = trimmed_before.len();
        if let Some(offset) = before[ws_start..].find('\n') {
            normalized.truncate(ws_start + offset);
        }
    }

    if trim_js(&normalized).is_empty() {
        None
    } else {
        Some(normalized)
    }
}

pub fn derive_item_title(description: Option<&str>, document_title: Option<&str>) -> String {
    if let Some(description) = description {
        for line in description.split('\n') {
            let trimmed = trim_js(line);
            if !trimmed.is_empty() && trimmed != "展开" && trimmed != "收起" {
                return trimmed.to_string();
            }
        }
    }

    let mut stripped = normalize_text(document_title.unwrap_or(""));
    if let Some(prefix) = stripped.strip_suffix("_闲鱼") {
        stripped = prefix.to_string();
    }
    if let Some(prefix) = stripped.strip_suffix("闲鱼") {
        let before_dash = prefix.trim_end_matches(' ');
        if let Some(before_dash) = before_dash.strip_suffix('-') {
            stripped = before_dash.trim_end_matches(' ').to_string();
        }
    }
    if stripped.is_empty() || stripped == "闲鱼" {
        return String::new();
    }
    if let Some(rest) = stripped.strip_prefix("闲鱼") {
        let after_ws = rest.trim_start_matches(' ');
        if after_ws.starts_with('-') || after_ws.starts_with('_') {
            return String::new();
        }
    }
    stripped
}

fn relative_time_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[0-9]+ *(?:分钟|小时|天)前").unwrap())
}

pub fn classify_seller_labels(labels: &[String]) -> SellerLabelsClassification {
    let mut result = SellerLabelsClassification::default();

    for raw in labels {
        let label = normalize_text(raw);
        if label.is_empty() {
            continue;
        }
        if result.rating_text.is_none() && label.contains("好评") {
            result.rating_text = Some(label);
            continue;
        }
        if result.sold_text.is_none()
            && (label.contains("卖出") || label.contains("已售") || label.contains("销量"))
        {
            result.sold_text = Some(label);
            continue;
        }
        if result.account_age.is_none() && (label.contains("来闲鱼") || label.contains("闲鱼龄"))
        {
            result.account_age = Some(label);
            continue;
        }
        if result.last_active.is_none()
            && (label.contains("擦亮")
                || label.contains("来过")
                || label.contains("活跃")
                || label.contains("在线")
                || relative_time_regex().is_match(&label))
        {
            result.last_active = Some(label);
            continue;
        }
        if result.location.is_none()
            && !(label.contains("卖家")
                || label.contains("信用")
                || label.contains("认证")
                || label.contains("鱼小铺")
                || label.contains("闲鱼号"))
        {
            result.location = Some(label);
        }
    }

    result
}

fn normalize_profile_url(value: Option<&str>) -> Option<String> {
    let value = value?;
    let trimmed = trim_js(value);
    if trimmed.is_empty() {
        return None;
    }
    let base = Url::parse(XIANYU_ORIGIN).ok()?;
    let mut url = Url::options().base_url(Some(&base)).parse(trimmed).ok()?;
    let scheme = url.scheme();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let _ = url.set_scheme("https");
    url.set_fragment(None);
    Some(url.as_str().to_string())
}

fn user_id_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[?&]userId=([0-9]+)").unwrap())
}

fn build_seller(raw: Option<&RawItemSeller>) -> SellerDetail {
    let raw = match raw {
        Some(raw) => raw,
        None => {
            return SellerDetail {
                id: None,
                name: None,
                url: None,
                location: None,
                last_active: None,
                account_age: None,
                sold_text: None,
                rating_text: None,
            }
        }
    };

    let url = normalize_profile_url(raw.url.as_deref());
    let id = url
        .as_deref()
        .and_then(|value| user_id_regex().captures(value))
        .and_then(|captures| captures.get(1))
        .map(|m| m.as_str().to_string());
    let labels = classify_seller_labels(&raw.labels);
    let name_text = normalize_text(raw.name.as_deref().unwrap_or(""));
    SellerDetail {
        id,
        name: if name_text.is_empty() {
            None
        } else {
            Some(name_text)
        },
        url,
        location: labels.location,
        last_active: labels.last_active,
        account_age: labels.account_age,
        sold_text: labels.sold_text,
        rating_text: labels.rating_text,
    }
}

fn normalize_attributes(attributes: &[RawItemAttribute]) -> Vec<ItemAttribute> {
    let mut result = Vec::new();
    let mut seen = HashSet::new();

    for attribute in attributes {
        let mut name = normalize_text(&attribute.name);
        while name.ends_with(':') || name.ends_with('：') {
            name.pop();
        }
        let value = trim_js(&attribute.value).to_string();
        if name.is_empty() || value.is_empty() {
            continue;
        }
        let key = format!("{}\u{0000}{}", name, value);
        if !seen.insert(key) {
            continue;
        }
        result.push(ItemAttribute { name, value });
    }

    result
}

fn build_promotions(raw: &RawItemDetail) -> Vec<String> {
    let mut values = Vec::new();
    values.push(normalize_text(
        raw.price
            .as_ref()
            .and_then(|price| price.fans.as_deref())
            .unwrap_or(""),
    ));
    for discount in &raw.discounts {
        values.push(normalize_text(discount));
    }
    values.push(normalize_text(raw.direct_buy.as_deref().unwrap_or("")));
    values.push(normalize_text(
        raw.price
            .as_ref()
            .and_then(|price| price.origin.as_deref())
            .unwrap_or(""),
    ));
    unique_strings(&values)
}

pub fn parse_item_detail(raw: &RawItemDetail, fetched_at: &str) -> ItemDetail {
    let price = raw.price.as_ref();
    let price_text = format_price_text(
        price.and_then(|value| value.symbol.as_deref()),
        price.and_then(|value| value.number.as_deref()),
        None,
    );
    let range = parse_price_range(price_text.as_deref());
    let description = normalize_description(raw.description.as_deref());
    let title = derive_item_title(description.as_deref(), Some(raw.document_title.as_str()));
    let shipping_source = price
        .and_then(|value| value.shipping.as_deref())
        .unwrap_or("");
    let shipping_owned = normalize_text(shipping_source);
    let shipping_text = if shipping_owned.is_empty() {
        None
    } else {
        Some(shipping_owned)
    };
    let want_owned = normalize_text(raw.want_text.as_deref().unwrap_or(""));
    let want_text = if want_owned.is_empty() {
        None
    } else {
        Some(want_owned)
    };
    let view_owned = normalize_text(raw.view_text.as_deref().unwrap_or(""));
    let view_text = if view_owned.is_empty() {
        None
    } else {
        Some(view_owned)
    };
    let seller = build_seller(raw.seller.as_ref());
    let attributes = normalize_attributes(&raw.attributes);
    let images = select_item_images(&raw.images);
    let service_values: Vec<String> = raw.services.iter().map(|s| normalize_text(s)).collect();
    let services = unique_strings(&service_values);
    let promotions = build_promotions(raw);

    let mut warnings: Vec<String> = Vec::new();
    if price_text.is_none() {
        warnings.push("price: not found".to_string());
    }
    if description.is_none() {
        warnings.push("description: not found".to_string());
    }
    if raw.seller.is_none() {
        warnings.push("seller: not found".to_string());
    } else {
        let mut missing: Vec<&str> = Vec::new();
        if seller.location.is_none() {
            missing.push("location");
        }
        if seller.last_active.is_none() {
            missing.push("lastActive");
        }
        if seller.account_age.is_none() {
            missing.push("accountAge");
        }
        if seller.sold_text.is_none() {
            missing.push("soldText");
        }
        if seller.rating_text.is_none() {
            missing.push("ratingText");
        }
        if !missing.is_empty() {
            warnings.push(format!("seller: missing {}", missing.join(", ")));
        }
    }
    if attributes.is_empty() {
        warnings.push("attributes: not found".to_string());
    }
    if images.is_empty() {
        warnings.push("images: not found".to_string());
    }
    if shipping_text.is_none() {
        warnings.push("shipping: not found".to_string());
    }
    if want_text.is_none() {
        warnings.push("wants: not found".to_string());
    }
    if view_text.is_none() {
        warnings.push("views: not found".to_string());
    }
    if let Some(expand_error) = &raw.expand_error {
        warnings.push(format!(
            "description: expand click failed: {}",
            expand_error
        ));
    }
    let has_fans = price
        .and_then(|value| value.fans.as_deref())
        .map(|fans| !fans.is_empty())
        .unwrap_or(false);
    if raw.direct_buy.is_some() || has_fans {
        warnings.push(
            "price: page also shows an alternate price; priceMin/priceMax use the headline price"
                .to_string(),
        );
    }

    ItemDetail {
        id: raw.requested_id.clone(),
        url: canonical_item_url(&raw.requested_id),
        title,
        description: description.unwrap_or_default(),
        price_text,
        price_min: range.min,
        price_max: range.max,
        shipping_text,
        promotions,
        services,
        want_text,
        view_text,
        seller,
        attributes,
        images,
        fetched_at: fetched_at.to_string(),
        warnings,
    }
}

pub fn parse_item_detail_from_value(raw: &Value, fetched_at: &str) -> Result<ItemDetail, String> {
    if !raw.is_object() {
        return Err("item detail must be an object".to_string());
    }
    let parsed: RawItemDetail = serde_json::from_value(raw.clone()).map_err(|e| e.to_string())?;
    Ok(parse_item_detail(&parsed, fetched_at))
}

const ITEM_SCRIPT_PREFIX: &str = r####"
const INPUT = "####;

const ITEM_SCRIPT_SUFFIX: &str = r####";
const page = await getPage("p2");
const MAIN_SELECTOR = '[class*="item-main-info--"]';
const itemUrl = "https://www.goofish.com/item?id=" + encodeURIComponent(INPUT.id);

try {
  await page.goto(itemUrl, { timeout: 45000 });
} catch (error) {
  const message = error && error.message ? String(error.message) : String(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

await page.waitForFunction((selector) => {
  if (document.querySelector(selector)) {
    return true;
  }
  const body = document.body ? document.body.innerText || "" : "";
  return /宝贝被删掉|不存在|已下架|已售出/.test(body);
}, MAIN_SELECTOR, { timeout: 30000 });

const missing = await page.evaluate((selector) => !document.querySelector(selector), MAIN_SELECTOR);
if (missing) {
  const info = await page.evaluate(() => ({
    url: location.href,
    documentTitle: document.title,
    body: document.body ? (document.body.innerText || "").slice(0, 500) : "",
  }));
  if (/请完成.*验证|访问受限|安全验证|登录后查看|扫码登录/.test(info.body)) {
    return { status: "blocked", requestedId: INPUT.id, url: info.url, documentTitle: info.documentTitle, reason: "login or verification required" };
  }
  return { status: "missing", requestedId: INPUT.id, url: info.url, documentTitle: info.documentTitle, reason: "item deleted or unavailable" };
}

const expand = await page.evaluate((selector) => {
  const main = document.querySelector(selector);
  if (!main) {
    return { count: 0 };
  }
  let count = 0;
  for (const element of main.querySelectorAll("*")) {
    if (element.children.length === 0 && (element.textContent || "").trim() === "展开") {
      count += 1;
    }
  }
  return { count: count };
}, MAIN_SELECTOR);

let expandClicked = false;
let expandError = null;
if (expand.count > 0) {
  try {
    await page.click('text="展开"', { timeout: 3000 });
    expandClicked = true;
  } catch (error) {
    try {
      await page.click('css=[class*="item-main-info--"] :text-is("展开")', { timeout: 3000 });
      expandClicked = true;
    } catch (fallbackError) {
      expandError = fallbackError && fallbackError.message ? String(fallbackError.message) : String(fallbackError);
    }
  }
}

const raw = await page.evaluate((requestedId) => {
  const clean = (value) => (value == null ? "" : String(value)).replace(/\s+/g, " ").trim();
  const text = (element) => (element ? clean(element.innerText != null && element.innerText !== "" ? element.innerText : element.textContent) : null);
  const rawText = (element) => (element ? String(element.innerText != null && element.innerText !== "" ? element.innerText : element.textContent || "") : "");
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
  const all = (root, prefix) => {
    const values = [];
    if (!root) {
      return values;
    }
    for (const node of root.querySelectorAll('[class*="' + prefix + '"]')) {
      if (classHas(node, prefix)) {
        values.push(node);
      }
    }
    return values;
  };

  const main = document.querySelector('[class*="item-main-info--"]');
  if (!main) {
    return null;
  }

  const valueBox = pick(main, "value--");
  const priceTips = pick(main, "tips--");
  const symbol = valueBox ? pick(valueBox, "symbol--") : null;
  const number = valueBox ? pick(valueBox, "price--") : null;
  const origin = valueBox ? pick(valueBox, "origin--") : null;
  const shipping = valueBox ? pick(valueBox, "post--") : null;
  const fans = valueBox ? pick(valueBox, "fans--") : null;

  const wantBox = priceTips ? pick(priceTips, "want--") : null;
  const wantLeaves = [];
  if (wantBox) {
    for (const element of wantBox.querySelectorAll("*")) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (value !== "") {
        wantLeaves.push(value);
      }
    }
  }
  const wantText = wantLeaves.find((value) => value.indexOf("想要") !== -1) || null;
  const viewText = wantLeaves.find((value) => value.indexOf("浏览") !== -1) || null;

  const discounts = [];
  if (priceTips) {
    for (const element of priceTips.querySelectorAll('[class*="discount"]')) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (value !== "") {
        discounts.push(value);
      }
    }
  }

  let directBuy = null;
  if (priceTips) {
    for (const element of priceTips.querySelectorAll("*")) {
      if (element.children.length !== 0) {
        continue;
      }
      const value = clean(element.textContent);
      if (/^直接买\s*[¥￥]/.test(value)) {
        directBuy = value;
        break;
      }
    }
  }

  const descriptionRoot = pick(main, "notLoginContainer--") || pick(main, "main--");
  const descEl = descriptionRoot
    ? pick(descriptionRoot, "desc--")
    : all(main, "desc--").find((element) => !element.closest('[class*="card--"]')) || null;
  const description = descEl ? rawText(descEl) : null;

  const labelsRoot = pick(main, "labels--");
  const attributes = [];
  if (labelsRoot) {
    for (const item of all(labelsRoot, "item--")) {
      const labelEl = pick(item, "label--");
      const valueEl = pick(item, "value--");
      const name = labelEl ? String(labelEl.textContent || "").replace(/\s+/g, "").replace(/[:：]+$/, "") : "";
      const value = valueEl ? String(valueEl.textContent || "").trim() : "";
      if (name !== "" && value !== "") {
        attributes.push({ name: name, value: value });
      }
    }
  }

  const sellerRoot = document.querySelector('[class*="item-user-container--"]');
  let seller = null;
  if (sellerRoot) {
    const link = sellerRoot.querySelector('a[href*="userId="]');
    seller = {
      url: link ? link.href : null,
      name: text(pick(sellerRoot, "item-user-info-nick--")),
      labels: all(sellerRoot, "item-user-info-label--").map(text).filter((value) => value !== null && value !== ""),
    };
  }

  const windowRoot = pick(document, "item-main-window--");
  const images = [];
  if (windowRoot) {
    for (const image of windowRoot.querySelectorAll("img")) {
      const source = image.getAttribute("src") || image.currentSrc || "";
      if (source !== "") {
        images.push(source);
      }
    }
  }

  const services = all(document, "promise--").map(text).filter((value) => value !== null && value !== "");

  return {
    status: "ok",
    requestedId: requestedId,
    url: location.href,
    documentTitle: document.title,
    price: {
      symbol: text(symbol),
      number: text(number),
      origin: text(origin),
      shipping: text(shipping),
      fans: text(fans),
    },
    wantText: wantText,
    viewText: viewText,
    description: description,
    attributes: attributes,
    seller: seller,
    images: images,
    services: services,
    discounts: discounts,
    directBuy: directBuy,
  };
}, INPUT.id);

if (!raw) {
  throw new Error("Xianyu item page did not render item-main-info");
}
raw.expandClicked = expandClicked;
raw.expandError = expandError;
return raw;
"####;

#[derive(Serialize)]
struct ItemScriptInput<'a> {
    id: &'a str,
}

pub fn build_item_script(id: &str) -> String {
    let input_json =
        serde_json::to_string(&ItemScriptInput { id }).unwrap_or_else(|_| "{}".to_string());
    let mut script = String::with_capacity(
        ITEM_SCRIPT_PREFIX.len() + input_json.len() + ITEM_SCRIPT_SUFFIX.len(),
    );
    script.push_str(ITEM_SCRIPT_PREFIX);
    script.push_str(&input_json);
    script.push_str(ITEM_SCRIPT_SUFFIX);
    script
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const IMAGE_BASE: &str = "https://img.alicdn.com/bao/uploaded/i2/3073438456/O1CN01huKYCPSHPkH3thOC_!!4611686018427384568-0-xy_item.jpg";
    const IMAGE_OTHER: &str = "https://img.alicdn.com/bao/uploaded/i4/3073438456/O1CN01zRJuWzhkqBH2vHAO_!!4611686018427384568-0-xy_item.jpg";

    fn detail() -> RawItemDetail {
        RawItemDetail {
            status: "ok".to_string(),
            requested_id: "1107408813172".to_string(),
            url: "https://www.goofish.com/item?id=1107408813172".to_string(),
            document_title: "Switch 健身环大冒险 卡带有包装_闲鱼".to_string(),
            price: Some(RawItemPrice {
                symbol: Some("¥".to_string()),
                number: Some("170".to_string()),
                origin: Some("原价¥400".to_string()),
                shipping: Some("包邮".to_string()),
                fans: None,
            }),
            want_text: Some("3人想要".to_string()),
            view_text: Some("92浏览".to_string()),
            description: Some(
                "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带 港版中文 功能正常 包邮\n\n任天堂 Switch《健身环大冒险》，个人闲置出。"
                    .to_string(),
            ),
            attributes: vec![
                RawItemAttribute {
                    name: "品牌".to_string(),
                    value: "Nintendo Switch".to_string(),
                },
                RawItemAttribute {
                    name: "游戏名称".to_string(),
                    value: "健身环大冒险".to_string(),
                },
            ],
            seller: Some(RawItemSeller {
                url: Some("https://www.goofish.com/personal?userId=3073438456".to_string()),
                name: Some("奎桑提的神秘商店".to_string()),
                labels: vec![
                    "乐东".to_string(),
                    "34分钟前来过".to_string(),
                    "来闲鱼8年".to_string(),
                    "卖出102件宝贝".to_string(),
                    "好评率92%".to_string(),
                ],
            }),
            images: vec![
                format!("{}_220x10000Q90.jpg_.webp", IMAGE_BASE),
                format!("{}_Q90.jpg_.webp", IMAGE_BASE),
                format!("{}_790x10000Q90.jpg_.webp", IMAGE_OTHER),
            ],
            services: vec!["担保交易".to_string()],
            discounts: vec![],
            direct_buy: None,
            expand_clicked: false,
            expand_error: None,
        }
    }

    #[test]
    fn select_item_images_prefers_the_largest_variant_and_drops_duplicates_and_icons() {
        let images = select_item_images(&[
            format!("{}_220x10000Q90.jpg_.webp", IMAGE_BASE),
            format!("{}_790x10000Q90.jpg_.webp", IMAGE_BASE),
            format!("{}_Q90.jpg_.webp", IMAGE_BASE),
            format!("{}_220x10000Q90.jpg_.webp", IMAGE_BASE),
            format!("{}_790x10000Q90.jpg_.webp", IMAGE_OTHER),
            format!("{}_Q90.jpg_.webp", IMAGE_OTHER),
            "//img.alicdn.com/bao/uploaded/i4/O1CN01d30jqI1yegIjj7ows_!!0-fleamarket.jpg_110x10000Q90.jpg_.webp".to_string(),
            "https://gw.alicdn.com/imgextra/i1/abc-2-tps-84-60.png".to_string(),
        ]);

        assert_eq!(
            images,
            vec![
                format!("{}_Q90.jpg_.webp", IMAGE_BASE),
                format!("{}_Q90.jpg_.webp", IMAGE_OTHER),
            ]
        );
    }

    #[test]
    fn select_item_images_falls_back_to_the_widest_resized_variant() {
        assert_eq!(
            select_item_images(&[
                format!("{}_220x10000Q90.jpg_.webp", IMAGE_BASE),
                format!("{}_790x10000Q90.jpg_.webp", IMAGE_BASE),
            ]),
            vec![format!("{}_790x10000Q90.jpg_.webp", IMAGE_BASE)]
        );
    }

    #[test]
    fn normalize_description_keeps_the_full_text_and_drops_a_trailing_expand_toggle() {
        assert_eq!(
            normalize_description(Some("标题\n正文  \n展开")),
            Some("标题\n正文".to_string())
        );
        assert_eq!(
            normalize_description(Some("标题\r\n正文")),
            Some("标题\n正文".to_string())
        );
        assert_eq!(normalize_description(Some("   ")), None);
        assert_eq!(normalize_description(None), None);
        assert_eq!(
            normalize_description(Some("标题\n正文\n收起  ")),
            Some("标题\n正文".to_string())
        );
    }

    #[test]
    fn derive_item_title_uses_the_first_description_line_and_falls_back_to_the_document_title() {
        assert_eq!(
            derive_item_title(
                Some("Switch 健身环大冒险\n原装健身环"),
                Some("ignored_闲鱼")
            ),
            "Switch 健身环大冒险"
        );
        assert_eq!(
            derive_item_title(None, Some("Switch 健身环大冒险_闲鱼")),
            "Switch 健身环大冒险"
        );
        assert_eq!(derive_item_title(None, Some("闲鱼 - 闲不住？上闲鱼！")), "");
        assert_eq!(derive_item_title(None, None), "");
        assert_eq!(
            derive_item_title(None, Some("Switch 健身环大冒险 - 闲鱼")),
            "Switch 健身环大冒险"
        );
    }

    #[test]
    fn classify_seller_labels_splits_profile_labels_by_meaning() {
        assert_eq!(
            classify_seller_labels(&[
                "乐东".to_string(),
                "34分钟前来过".to_string(),
                "来闲鱼8年".to_string(),
                "卖出102件宝贝".to_string(),
                "好评率92%".to_string(),
            ]),
            SellerLabelsClassification {
                location: Some("乐东".to_string()),
                last_active: Some("34分钟前来过".to_string()),
                account_age: Some("来闲鱼8年".to_string()),
                sold_text: Some("卖出102件宝贝".to_string()),
                rating_text: Some("好评率92%".to_string()),
            }
        );
        assert_eq!(
            classify_seller_labels(&["卖家信用极好".to_string(), "刚刚擦亮".to_string(),]),
            SellerLabelsClassification {
                location: None,
                last_active: Some("刚刚擦亮".to_string()),
                account_age: None,
                sold_text: None,
                rating_text: None,
            }
        );
    }

    #[test]
    fn parse_item_detail_maps_every_detail_field() {
        let result = parse_item_detail(&detail(), "2026-12-13T00:00:00.000Z");

        assert_eq!(result.id, "1107408813172");
        assert_eq!(result.url, "https://www.goofish.com/item?id=1107408813172");
        assert_eq!(result.title, "Switch 健身环大冒险 卡带有包装");
        assert_eq!(
            result.description,
            "Switch 健身环大冒险 卡带有包装\n原装健身环+卡带 港版中文 功能正常 包邮\n\n任天堂 Switch《健身环大冒险》，个人闲置出。"
        );
        assert_eq!(result.price_text, Some("¥170".to_string()));
        assert_eq!(result.price_min, Some(170.0));
        assert_eq!(result.price_max, Some(170.0));
        assert_eq!(result.shipping_text, Some("包邮".to_string()));
        assert_eq!(result.promotions, vec!["原价¥400".to_string()]);
        assert_eq!(result.services, vec!["担保交易".to_string()]);
        assert_eq!(result.want_text, Some("3人想要".to_string()));
        assert_eq!(result.view_text, Some("92浏览".to_string()));
        assert_eq!(result.seller.id, Some("3073438456".to_string()));
        assert_eq!(result.seller.name, Some("奎桑提的神秘商店".to_string()));
        assert_eq!(
            result.seller.url,
            Some("https://www.goofish.com/personal?userId=3073438456".to_string())
        );
        assert_eq!(result.seller.location, Some("乐东".to_string()));
        assert_eq!(result.seller.last_active, Some("34分钟前来过".to_string()));
        assert_eq!(result.seller.account_age, Some("来闲鱼8年".to_string()));
        assert_eq!(result.seller.sold_text, Some("卖出102件宝贝".to_string()));
        assert_eq!(result.seller.rating_text, Some("好评率92%".to_string()));
        assert_eq!(result.attributes.len(), 2);
        assert_eq!(result.attributes[0].name, "品牌");
        assert_eq!(result.attributes[0].value, "Nintendo Switch");
        assert_eq!(result.attributes[1].name, "游戏名称");
        assert_eq!(result.attributes[1].value, "健身环大冒险");
        assert_eq!(result.images.len(), 2);
        assert_eq!(result.fetched_at, "2026-12-13T00:00:00.000Z");
        assert_eq!(result.warnings, Vec::<String>::new());
    }

    #[test]
    fn parse_item_detail_reports_missing_non_critical_fields() {
        let mut raw = detail();
        raw.price = None;
        raw.want_text = None;
        raw.view_text = None;
        raw.description = None;
        raw.attributes = vec![];
        raw.seller = None;
        raw.images = vec![];
        raw.services = vec![];
        raw.discounts = vec![];
        raw.direct_buy = None;
        let result = parse_item_detail(&raw, "2026-12-13T00:00:00.000Z");

        assert_eq!(result.price_text, None);
        assert_eq!(result.price_min, None);
        assert_eq!(result.price_max, None);
        assert_eq!(result.description, "");
        assert_eq!(result.title, "Switch 健身环大冒险 卡带有包装");
        assert_eq!(result.seller.id, None);
        for expected in [
            "price: not found",
            "description: not found",
            "seller: not found",
            "attributes: not found",
            "images: not found",
            "shipping: not found",
            "wants: not found",
            "views: not found",
        ] {
            assert!(
                result.warnings.iter().any(|warning| warning == expected),
                "missing warning: {}",
                expected
            );
        }
    }

    #[test]
    fn parse_item_detail_surfaces_alternate_prices_and_expand_failures() {
        let mut raw = detail();
        raw.price = Some(RawItemPrice {
            symbol: Some("¥".to_string()),
            number: Some("0.01".to_string()),
            origin: Some("原价¥199".to_string()),
            shipping: Some("包邮".to_string()),
            fans: Some("2人小刀价".to_string()),
        });
        raw.discounts = vec!["闲鱼币大额抵0.01元".to_string()];
        raw.direct_buy = Some("直接买 ￥1.30".to_string());
        raw.expand_error = Some("Timeout 3000ms exceeded".to_string());
        let result = parse_item_detail(&raw, "2026-12-13T00:00:00.000Z");

        assert_eq!(
            result.promotions,
            vec![
                "2人小刀价".to_string(),
                "闲鱼币大额抵0.01元".to_string(),
                "直接买 ￥1.30".to_string(),
                "原价¥199".to_string(),
            ]
        );
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.starts_with("price: page also shows")));
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning.starts_with("description: expand click failed")));
    }

    #[test]
    fn parse_item_detail_from_value_tolerates_missing_fields() {
        let value = json!({
            "status": "ok",
            "requestedId": "1107408813172",
            "url": "https://www.goofish.com/item?id=1107408813172",
            "documentTitle": "Switch 健身环大冒险 卡带有包装_闲鱼",
            "price": null,
            "wantText": null,
            "viewText": null,
            "description": null,
            "attributes": null,
            "seller": null,
            "images": null,
            "services": null,
            "discounts": null,
            "directBuy": null
        });
        let result = parse_item_detail_from_value(&value, "2026-12-13T00:00:00.000Z").unwrap();
        assert_eq!(result.id, "1107408813172");
        assert_eq!(result.title, "Switch 健身环大冒险 卡带有包装");
        assert!(result
            .warnings
            .iter()
            .any(|warning| warning == "seller: not found"));
        assert!(parse_item_detail_from_value(&json!([1, 2, 3]), "now").is_err());
    }

    #[test]
    fn build_item_script_embeds_the_id_and_uses_the_p2_page() {
        let script = build_item_script("1107408813172");
        assert!(script.contains("getPage(\"p2\")"));
        assert!(script.contains("const INPUT = {\"id\":\"1107408813172\"};"));
        assert!(script.contains("item-main-info--"));
        assert!(script.contains("notLoginContainer--"));
        assert!(script.contains("text=\"展开\""));
        assert!(!script.contains("${"));
    }
}

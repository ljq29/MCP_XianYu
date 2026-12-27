use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;

use super::search::normalize_text;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemSkuResult {
    pub id: String,
    pub url: String,
    pub has_sku: bool,
    pub selected_sku_id: Option<String>,
    pub price_text: Option<String>,
    #[serde(serialize_with = "crate::xianyu::types::serialize_opt_number")]
    pub price_min: Option<f64>,
    #[serde(serialize_with = "crate::xianyu::types::serialize_opt_number")]
    pub price_max: Option<f64>,
    pub specifications: Vec<SkuSpecification>,
    pub variants: Vec<SkuVariant>,
    pub fetched_at: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkuSpecification {
    pub id: String,
    pub name: String,
    pub options: Vec<SkuOption>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkuOption {
    pub id: String,
    pub value: String,
    pub selectable: bool,
    pub selected: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkuVariant {
    pub id: String,
    pub path: String,
    pub specifications: Vec<super::types::ItemAttribute>,
    #[serde(serialize_with = "crate::xianyu::types::serialize_opt_number")]
    pub price: Option<f64>,
    pub price_text: Option<String>,
    #[serde(serialize_with = "crate::xianyu::types::serialize_opt_number")]
    pub quantity: Option<f64>,
    pub sold_out: bool,
    pub image_url: Option<String>,
}

const XIANYU_ORIGIN: &str = "https://www.goofish.com";

fn canonical_item_url_local(id: &str) -> String {
    format!("{}/item?id={}", XIANYU_ORIGIN, encode_uri_component(id))
}

fn encode_uri_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let ch = byte as char;
        if ch.is_ascii_alphanumeric()
            || matches!(ch, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(ch);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

fn as_record(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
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
        return format!("{}", value as i128);
    }
    format!("{}", value)
}

fn to_text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Value::Number(number) => {
            if let Some(i) = number.as_i64() {
                Some(i.to_string())
            } else if let Some(u) = number.as_u64() {
                Some(u.to_string())
            } else {
                let f = number.as_f64()?;
                if f.is_finite() {
                    Some(js_number_string(f))
                } else {
                    None
                }
            }
        }
        _ => None,
    }
}

fn strip_price_prefix(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix('¥').or_else(|| text.strip_prefix('￥')) {
        rest.trim_start()
    } else {
        text
    }
}

fn to_finite_number(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64().filter(|parsed| parsed.is_finite()),
        Value::String(raw) => {
            let cleaned: String = raw.trim().chars().filter(|c| *c != ',').collect();
            let text = strip_price_prefix(&cleaned);
            if text.is_empty() {
                return None;
            }
            match text.parse::<f64>() {
                Ok(parsed) if parsed.is_finite() => Some(parsed),
                _ => None,
            }
        }
        _ => None,
    }
}

fn to_boolean(value: Option<&Value>, fallback: bool) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().map(|n| n != 0.0).unwrap_or(fallback),
        Some(Value::String(raw)) => {
            let text = raw.trim().to_ascii_lowercase();
            if text == "true" || text == "1" || text == "yes" {
                true
            } else if text == "false" || text == "0" || text == "no" || text.is_empty() {
                false
            } else {
                fallback
            }
        }
        _ => fallback,
    }
}

fn parse_specifications(value: Option<&Value>) -> Vec<SkuSpecification> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut specifications = Vec::new();
    for raw_specification in items {
        let Some(specification) = as_record(raw_specification) else {
            continue;
        };
        let Some(id) = to_text(specification.get("specificationId")) else {
            continue;
        };
        let name = specification
            .get("specificationName")
            .and_then(Value::as_str)
            .map(normalize_text)
            .unwrap_or_default();
        if name.is_empty() {
            continue;
        }

        let mut options = Vec::new();
        let raw_options = specification
            .get("specificationList")
            .and_then(Value::as_array)
            .map(|items| items.as_slice())
            .unwrap_or(&[]);
        for raw_option in raw_options {
            let Some(option) = as_record(raw_option) else {
                continue;
            };
            let Some(option_id) = to_text(option.get("id")) else {
                continue;
            };
            let option_value = option
                .get("value")
                .and_then(Value::as_str)
                .map(normalize_text)
                .unwrap_or_default();
            if option_value.is_empty() {
                continue;
            }
            let selectable = match option.get("canSelected") {
                None | Some(Value::Null) => true,
                other => to_boolean(other, true),
            };
            options.push(SkuOption {
                id: option_id,
                value: option_value,
                selectable,
                selected: to_boolean(option.get("selected"), false),
            });
        }

        specifications.push(SkuSpecification { id, name, options });
    }

    specifications
}

fn variant_price_text(raw: Option<&Value>, price: Option<f64>) -> Option<String> {
    price?;
    let text = to_text(raw)?;
    Some(format!("¥{}", strip_price_prefix(&text)))
}

fn price_token_from_text(raw: Option<String>, price: Option<f64>) -> Option<String> {
    price?;
    if let Some(text) = raw {
        let cleaned = strip_price_prefix(&text).to_string();
        if cleaned.chars().any(|c| c.is_ascii_digit()) {
            return Some(cleaned);
        }
    }
    Some(js_number_string(price?))
}

fn map_variant_path(
    path: &str,
    specifications: &[SkuSpecification],
    index: &HashMap<String, (String, String)>,
) -> Result<Vec<super::types::ItemAttribute>, String> {
    let parts: Vec<&str> = path
        .split('#')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(format!("Cannot map SKU path \"{}\": empty path", path));
    }

    let mut mapped = Vec::with_capacity(parts.len());
    for part in &parts {
        let Some((name, value)) = index.get(*part) else {
            return Err(format!(
                "Cannot map SKU path \"{}\": unknown option id \"{}\"",
                path, part
            ));
        };
        mapped.push(super::types::ItemAttribute {
            name: name.clone(),
            value: value.clone(),
        });
    }

    if mapped.len() != specifications.len() {
        return Err(format!(
            "Cannot map SKU path \"{}\": expected {} specification values, got {}",
            path,
            specifications.len(),
            mapped.len()
        ));
    }

    Ok(mapped)
}

pub fn parse_sku_data(
    requested_id: &str,
    data: &Value,
    fetched_at: &str,
) -> Result<ItemSkuResult, String> {
    let empty = Map::new();
    let source = as_record(data).unwrap_or(&empty);
    let specifications = parse_specifications(source.get("specificationInfoList"));

    let mut option_index: HashMap<String, (String, String)> = HashMap::new();
    for specification in &specifications {
        for option in &specification.options {
            option_index
                .entry(option.id.clone())
                .or_insert_with(|| (specification.name.clone(), option.value.clone()));
        }
    }

    let mut variants = Vec::new();
    if let Some(raw_details) = source.get("skuInfoDetails").and_then(as_record) {
        for (path, raw_detail) in raw_details {
            let empty_detail = Map::new();
            let detail = as_record(raw_detail).unwrap_or(&empty_detail);
            let price = to_finite_number(detail.get("skuPrice"));
            let sku_id = to_text(detail.get("skuId"));
            let image_url = to_text(detail.get("skuPicUrl"));

            variants.push(SkuVariant {
                id: sku_id.unwrap_or_else(|| path.clone()),
                path: path.clone(),
                specifications: map_variant_path(path, &specifications, &option_index)?,
                price,
                price_text: variant_price_text(detail.get("skuPrice"), price),
                quantity: to_finite_number(detail.get("quantity")),
                sold_out: to_boolean(detail.get("soldOut"), false),
                image_url,
            });
        }
    }

    let selected = source.get("selectedSkuData").and_then(as_record);
    let selected_sku_id = selected.and_then(|selected| to_text(selected.get("skuId")));

    let sku_item = source.get("skuItem").and_then(as_record);
    let item_min = sku_item.and_then(|item| to_finite_number(item.get("minSkuPrice")));
    let item_max = sku_item.and_then(|item| to_finite_number(item.get("maxSkuPrice")));
    let variant_prices: Vec<f64> = variants
        .iter()
        .filter_map(|variant| variant.price)
        .collect();
    let min = item_min.or_else(|| {
        if variant_prices.is_empty() {
            None
        } else {
            variant_prices.iter().copied().reduce(f64::min)
        }
    });
    let max = item_max.or_else(|| {
        if variant_prices.is_empty() {
            None
        } else {
            variant_prices.iter().copied().reduce(f64::max)
        }
    });

    let min_token = min.map(|value| {
        let item_text = sku_item.and_then(|item| to_text(item.get("minSkuPrice")));
        let variant_text = variants
            .iter()
            .find(|variant| variant.price == Some(value))
            .and_then(|variant| variant.price_text.clone());
        price_token_from_text(item_text, item_min)
            .or_else(|| price_token_from_text(variant_text, Some(value)))
            .unwrap_or_else(|| js_number_string(value))
    });
    let max_token = max.map(|value| {
        let item_text = sku_item.and_then(|item| to_text(item.get("maxSkuPrice")));
        let variant_text = variants
            .iter()
            .find(|variant| variant.price == Some(value))
            .and_then(|variant| variant.price_text.clone());
        price_token_from_text(item_text, item_max)
            .or_else(|| price_token_from_text(variant_text, Some(value)))
            .unwrap_or_else(|| js_number_string(value))
    });

    let price_text = match (min, max, min_token, max_token) {
        (Some(min), Some(max), Some(min_token), Some(max_token)) => {
            if min == max {
                Some(format!("¥{}", min_token))
            } else {
                Some(format!("¥{}-{}", min_token, max_token))
            }
        }
        (Some(_), _, Some(min_token), _) => Some(format!("¥{}", min_token)),
        (_, Some(_), _, Some(max_token)) => Some(format!("¥{}", max_token)),
        _ => None,
    };

    Ok(ItemSkuResult {
        id: requested_id.to_string(),
        url: canonical_item_url_local(requested_id),
        has_sku: !specifications.is_empty() && !variants.is_empty(),
        selected_sku_id,
        price_text,
        price_min: min,
        price_max: max,
        specifications,
        variants,
        fetched_at: fetched_at.to_string(),
    })
}

pub fn build_sku_script(id: &str) -> String {
    let input = serde_json::to_string(&serde_json::json!({ "id": id })).unwrap_or_default();
    let template = r##"
const INPUT = __INPUT__;
const API_MARKER = "mtop.taobao.idle.trade.order.render";
const SKU_KEYS = ["specificationInfoList", "skuInfoDetails", "selectedSkuData", "skuItem"];
const ORDER_URL = "https://www.goofish.com/create-order?itemId=" + encodeURIComponent(INPUT.id);
const TIMEOUT_MS = 30000;

const page = await getPage("p3");

function describe(error) {
  return error && error.message ? String(error.message) : String(error);
}

function findRenderResponse(events) {
  let found = null;
  if (!Array.isArray(events)) {
    return found;
  }
  for (const event of events) {
    if (!event || event.method !== "Network.responseReceived") {
      continue;
    }
    if (!event.params || !event.params.response) {
      continue;
    }
    const url = String(event.params.response.url || "");
    if (url.indexOf(API_MARKER) !== -1) {
      found = event;
    }
  }
  return found;
}

async function readPageState() {
  return await page.evaluate(() => {
    const text = document.body ? document.body.innerText || "" : "";
    return {
      order: /购买数量|订单信息/.test(text),
      blocked: /请完成.{0,8}验证|访问受限|安全验证|登录后查看|扫码登录|请先登录|请登录/.test(text),
      missing: /宝贝不存在|商品不存在|商品已失效|商品已下架|该商品已下架|已售罄|卖光了|无法购买|查询商品信息失败/.test(text),
    };
  });
}

await page.events();
await page.cdp("Network.enable");

try {
  await page.goto(ORDER_URL, { timeout: 45000 });
} catch (error) {
  const message = describe(error);
  if (!/timed?\s*out|timeout/i.test(message)) {
    throw error;
  }
}

let responseEvent = null;
let state = { order: false, blocked: false, missing: false };
const deadline = Date.now() + TIMEOUT_MS;

while (true) {
  const events = await page.events();
  const found = findRenderResponse(events);
  if (found) {
    responseEvent = found;
  }
  state = await readPageState();
  if (responseEvent || state.order || state.blocked || state.missing) {
    break;
  }
  if (Date.now() >= deadline) {
    break;
  }
  await page.waitForTimeout(400);
}

const trailing = findRenderResponse(await page.events());
if (trailing) {
  responseEvent = trailing;
}

if (!responseEvent) {
  if (state.blocked) {
    return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
  }
  if (state.missing) {
    return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
  }
  throw new Error("Xianyu order page did not emit " + API_MARKER + " response");
}

let bodyText;
try {
  const body = await page.cdp("Network.getResponseBody", {
    requestId: responseEvent.params.requestId,
  });
  bodyText =
    body && body.base64Encoded
      ? Buffer.from(String(body.body || ""), "base64").toString("utf8")
      : String(body && body.body ? body.body : "");
} catch (error) {
  throw new Error("Failed to read " + API_MARKER + " response body: " + describe(error));
}

let payload;
try {
  payload = JSON.parse(bodyText);
} catch {
  throw new Error("Xianyu order render response was not valid JSON");
}

const ret = Array.isArray(payload.ret) ? payload.ret.map(String) : [];
const retText = ret.join("; ");
const succeeded = ret.length === 0 || ret.some((line) => line.indexOf("SUCCESS") === 0);
if (!succeeded) {
  if (/SESSION|LOGIN|TOKEN|RGV587|VALIDATE|PUNISH|验证|登录/i.test(retText)) {
    return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
  }
  if (/QUERY_ITEM_INFO_FAILED|ITEM_NOT_FOUND|ITEM_OFF_SHELF|ITEM_SOLD|商品.{0,8}(不存在|失效|下架|售罄)/i.test(retText)) {
    return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
  }
  throw new Error("Xianyu order render failed: " + retText);
}

let root = payload.data;
if (typeof root === "string") {
  if (root.trim() === "") {
    root = null;
  } else {
    try {
      root = JSON.parse(root);
    } catch {
      throw new Error("Xianyu order render data was not valid JSON");
    }
  }
}

const components = root && Array.isArray(root.components) ? root.components : [];
let skuComponent = null;
for (const component of components) {
  const candidate = component && component.data;
  if (!candidate || typeof candidate !== "object") {
    continue;
  }
  for (const key of SKU_KEYS) {
    if (Object.prototype.hasOwnProperty.call(candidate, key)) {
      skuComponent = candidate;
      break;
    }
  }
  if (skuComponent) {
    break;
  }
}

if (skuComponent) {
  const picked = {};
  for (const key of SKU_KEYS) {
    if (Object.prototype.hasOwnProperty.call(skuComponent, key)) {
      picked[key] = skuComponent[key];
    }
  }
  return { status: "ok", requestedId: INPUT.id, data: picked };
}

if (!state.order && !state.blocked && !state.missing) {
  const remaining = deadline - Date.now();
  if (remaining > 0) {
    try {
      await page.waitForFunction(
        () => {
          const text = document.body ? document.body.innerText || "" : "";
          return /购买数量|订单信息/.test(text);
        },
        undefined,
        { timeout: Math.min(remaining, 5000) },
      );
    } catch {
      // The page may simply have no order panel to show.
    }
    state = await readPageState();
  }
}

if (state.blocked) {
  return { status: "blocked", requestedId: INPUT.id, reason: "login or verification required" };
}
if (state.missing) {
  return { status: "missing", requestedId: INPUT.id, reason: "item unavailable" };
}
if (state.order) {
  return { status: "ok", requestedId: INPUT.id, data: {} };
}

throw new Error("Xianyu order page rendered no SKU or item content");
"##;
    template.replace("__INPUT__", &input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FETCHED_AT: &str = "2026-12-13T00:00:00.000Z";

    fn sku_data(overrides: Value) -> Value {
        let mut base = json!({
            "specificationInfoList": [
                {
                    "specificationId": "-1",
                    "specificationName": "颜色",
                    "specificationList": [
                        { "id": "-1:-33", "value": "黑红拼色", "canSelected": "true", "selected": "true" },
                        { "id": "-1:-1", "value": "黑色", "canSelected": "true", "selected": "false" },
                        { "id": "-1:-2", "value": "白色", "canSelected": "false", "selected": "false" }
                    ]
                },
                {
                    "specificationId": "-2",
                    "specificationName": "轴体",
                    "specificationList": [
                        { "id": "-2:-4", "value": "红轴", "canSelected": "true", "selected": "true" },
                        { "id": "-2:-3", "value": "茶轴", "canSelected": "true", "selected": "false" }
                    ]
                }
            ],
            "skuInfoDetails": {
                "-1:-33#-2:-4": {
                    "skuId": "6162190488838",
                    "skuPrice": "89.00",
                    "quantity": "5",
                    "soldOut": "false",
                    "skuPicUrl": "https://img.alicdn.com/bao/uploaded/i1/example.jpg"
                },
                "-1:-1#-2:-3": {
                    "skuId": "6162190488839",
                    "skuPrice": "119.00",
                    "quantity": "0",
                    "soldOut": "true",
                    "skuPicUrl": ""
                }
            },
            "selectedSkuData": {
                "selectedPath": "-1:-33#-2:-4",
                "skuId": "6162190488838"
            },
            "skuItem": {
                "minSkuPrice": "89.00",
                "maxSkuPrice": "119.00"
            }
        });
        if let (Some(base_obj), Some(over_obj)) = (base.as_object_mut(), overrides.as_object()) {
            for (key, value) in over_obj {
                base_obj.insert(key.clone(), value.clone());
            }
        }
        base
    }

    #[test]
    fn parse_sku_data_maps_specifications_and_variants_in_source_order() {
        let result = parse_sku_data("1100375123917", &sku_data(json!({})), FETCHED_AT).unwrap();

        assert_eq!(result.id, "1100375123917");
        assert_eq!(result.url, "https://www.goofish.com/item?id=1100375123917");
        assert_eq!(result.fetched_at, FETCHED_AT);
        assert!(result.has_sku);
        assert_eq!(result.selected_sku_id.as_deref(), Some("6162190488838"));

        let value = serde_json::to_value(&result).unwrap();
        assert_eq!(
            value["specifications"],
            json!([
                {
                    "id": "-1",
                    "name": "颜色",
                    "options": [
                        { "id": "-1:-33", "value": "黑红拼色", "selectable": true, "selected": true },
                        { "id": "-1:-1", "value": "黑色", "selectable": true, "selected": false },
                        { "id": "-1:-2", "value": "白色", "selectable": false, "selected": false }
                    ]
                },
                {
                    "id": "-2",
                    "name": "轴体",
                    "options": [
                        { "id": "-2:-4", "value": "红轴", "selectable": true, "selected": true },
                        { "id": "-2:-3", "value": "茶轴", "selectable": true, "selected": false }
                    ]
                }
            ])
        );

        let paths: Vec<&str> = result.variants.iter().map(|v| v.path.as_str()).collect();
        assert_eq!(paths, vec!["-1:-33#-2:-4", "-1:-1#-2:-3"]);

        assert_eq!(
            value["variants"][0],
            json!({
                "id": "6162190488838",
                "path": "-1:-33#-2:-4",
                "specifications": [
                    { "name": "颜色", "value": "黑红拼色" },
                    { "name": "轴体", "value": "红轴" }
                ],
                "price": 89,
                "priceText": "¥89.00",
                "quantity": 5,
                "soldOut": false,
                "imageUrl": "https://img.alicdn.com/bao/uploaded/i1/example.jpg"
            })
        );
        assert_eq!(
            value["variants"][1],
            json!({
                "id": "6162190488839",
                "path": "-1:-1#-2:-3",
                "specifications": [
                    { "name": "颜色", "value": "黑色" },
                    { "name": "轴体", "value": "茶轴" }
                ],
                "price": 119,
                "priceText": "¥119.00",
                "quantity": 0,
                "soldOut": true,
                "imageUrl": null
            })
        );

        assert_eq!(result.price_min, Some(89.0));
        assert_eq!(result.price_max, Some(119.0));
        assert_eq!(result.price_text.as_deref(), Some("¥89.00-119.00"));
        assert_eq!(value["priceMin"], json!(89));
        assert_eq!(value["priceMax"], json!(119));
    }

    #[test]
    fn parse_sku_data_handles_an_item_without_sku_data() {
        let result = parse_sku_data("424242", &json!({}), FETCHED_AT).unwrap();

        assert_eq!(result.id, "424242");
        assert_eq!(result.url, "https://www.goofish.com/item?id=424242");
        assert!(!result.has_sku);
        assert_eq!(result.selected_sku_id, None);
        assert_eq!(result.price_text, None);
        assert_eq!(result.price_min, None);
        assert_eq!(result.price_max, None);
        assert!(result.specifications.is_empty());
        assert!(result.variants.is_empty());
    }

    #[test]
    fn parse_sku_data_treats_non_object_data_as_empty() {
        let result = parse_sku_data("424243", &json!([]), FETCHED_AT).unwrap();
        assert!(!result.has_sku);
        assert!(result.specifications.is_empty());
        assert!(result.variants.is_empty());
    }

    #[test]
    fn parse_sku_data_reports_specifications_without_variants_as_no_sku() {
        let data =
            sku_data(json!({ "skuInfoDetails": {}, "selectedSkuData": null, "skuItem": null }));
        let result = parse_sku_data("1", &data, FETCHED_AT).unwrap();

        assert!(!result.has_sku);
        assert_eq!(result.specifications.len(), 2);
        assert!(result.variants.is_empty());
        assert_eq!(result.price_text, None);
    }

    #[test]
    fn parse_sku_data_derives_price_range_from_variants_when_sku_item_is_missing() {
        let result =
            parse_sku_data("2", &sku_data(json!({ "skuItem": null })), FETCHED_AT).unwrap();

        assert_eq!(result.price_min, Some(89.0));
        assert_eq!(result.price_max, Some(119.0));
        assert_eq!(result.price_text.as_deref(), Some("¥89.00-119.00"));
    }

    #[test]
    fn parse_sku_data_renders_a_single_price_when_all_variants_cost_the_same() {
        let data = sku_data(json!({
            "skuInfoDetails": {
                "-1:-33#-2:-4": { "skuId": "1001", "skuPrice": "89.00", "quantity": "5", "soldOut": "false" },
                "-1:-1#-2:-3": { "skuId": "1002", "skuPrice": "89.00", "quantity": "2", "soldOut": "false" }
            },
            "selectedSkuData": null,
            "skuItem": null
        }));
        let result = parse_sku_data("3", &data, FETCHED_AT).unwrap();

        assert_eq!(result.price_min, Some(89.0));
        assert_eq!(result.price_max, Some(89.0));
        assert_eq!(result.price_text.as_deref(), Some("¥89.00"));
        assert_eq!(result.selected_sku_id, None);
        assert!(!result.variants[0].sold_out);
    }

    #[test]
    fn parse_sku_data_normalizes_invalid_price_quantity_and_image_values() {
        let data = sku_data(json!({
            "skuInfoDetails": {
                "-1:-33#-2:-4": {
                    "skuId": "2001",
                    "skuPrice": "not-a-price",
                    "quantity": "",
                    "soldOut": "false",
                    "skuPicUrl": "   "
                }
            },
            "selectedSkuData": null,
            "skuItem": null
        }));
        let result = parse_sku_data("4", &data, FETCHED_AT).unwrap();

        assert_eq!(result.variants.len(), 1);
        assert_eq!(result.variants[0].price, None);
        assert_eq!(result.variants[0].price_text, None);
        assert_eq!(result.variants[0].quantity, None);
        assert_eq!(result.variants[0].image_url, None);
        assert!(!result.variants[0].sold_out);
        assert_eq!(result.price_min, None);
        assert_eq!(result.price_max, None);
        assert_eq!(result.price_text, None);
    }

    #[test]
    fn parse_sku_data_accepts_boolean_and_string_sold_out_values() {
        let data = sku_data(json!({
            "skuInfoDetails": {
                "-1:-33#-2:-4": { "skuId": "3001", "skuPrice": "89", "quantity": "1", "soldOut": true },
                "-1:-1#-2:-3": { "skuId": "3002", "skuPrice": "90", "quantity": "1", "soldOut": "true" },
                "-1:-2#-2:-3": { "skuId": "3003", "skuPrice": "91", "quantity": "1", "soldOut": "0" }
            }
        }));
        let result = parse_sku_data("5", &data, FETCHED_AT).unwrap();

        let sold_out: Vec<bool> = result.variants.iter().map(|v| v.sold_out).collect();
        assert_eq!(sold_out, vec![true, true, false]);
    }

    #[test]
    fn parse_sku_data_throws_when_a_variant_path_cannot_be_mapped() {
        let data = sku_data(json!({
            "skuInfoDetails": {
                "-9:-99#-2:-4": {
                    "skuId": "4001",
                    "skuPrice": "89.00",
                    "quantity": "1",
                    "soldOut": "false"
                }
            },
            "selectedSkuData": null,
            "skuItem": null
        }));

        let error = parse_sku_data("6", &data, FETCHED_AT).unwrap_err();
        assert_eq!(
            error,
            "Cannot map SKU path \"-9:-99#-2:-4\": unknown option id \"-9:-99\""
        );
    }

    #[test]
    fn parse_sku_data_throws_when_a_variant_path_omits_a_specification() {
        let data = sku_data(json!({
            "skuInfoDetails": {
                "-1:-33": { "skuId": "5001", "skuPrice": "89.00", "quantity": "1", "soldOut": "false" }
            },
            "selectedSkuData": null,
            "skuItem": null
        }));

        let error = parse_sku_data("7", &data, FETCHED_AT).unwrap_err();
        assert_eq!(
            error,
            "Cannot map SKU path \"-1:-33\": expected 2 specification values, got 1"
        );
    }

    #[test]
    fn build_sku_script_reads_the_order_render_response_on_p3_without_submitting() {
        let script = build_sku_script("1100375123917");

        assert!(script.contains("getPage(\"p3\")"));
        assert!(script.contains("mtop.taobao.idle.trade.order.render"));
        assert!(script.contains("Network.enable"));
        assert!(script.contains("Network.getResponseBody"));
        assert!(script.contains("base64Encoded"));
        assert!(script.contains("create-order?itemId="));

        for key in [
            "specificationInfoList",
            "skuInfoDetails",
            "selectedSkuData",
            "skuItem",
        ] {
            assert!(script.contains(key), "script should reference {}", key);
        }

        assert!(!script.contains("确认购买"));
        let forbidden = regex::Regex::new(r"page\.click|提交订单|立即购买").unwrap();
        assert!(!forbidden.is_match(&script));
        let sensitive = regex::Regex::new(r"(?i)收货地址|手机号|address|phone|mobile").unwrap();
        assert!(!sensitive.is_match(&script));
        assert!(!script.contains("console.log"));
        assert!(!script.contains("${"));
        assert!(script.contains("const INPUT = {\"id\":\"1100375123917\"};"));
    }
}

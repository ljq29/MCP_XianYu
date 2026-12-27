use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use base64::Engine as _;
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use url::Url;

const DEFAULT_MAX_BYTES: usize = 5 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
const REFERER: &str = "https://www.goofish.com/";
const ACCEPT: &str = "image/jpeg,image/png,image/webp,*/*;q=0.8";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadedImage {
    pub url: String,
    pub mime_type: String,
    pub data: String,
    pub byte_length: usize,
}

#[derive(Debug, Clone)]
pub struct DownloadImagesOptions {
    pub max_bytes: usize,
    pub timeout_ms: u64,
}

impl Default for DownloadImagesOptions {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }
}

type BodyStream = Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>> + Send>>;

#[allow(dead_code)]
enum FetchBody {
    Stream(BodyStream),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone)]
struct FetchRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
}

struct FetchResponse {
    pub status: u16,
    pub status_text: String,
    pub content_type: Option<String>,
    pub content_length: Option<String>,
    pub body: FetchBody,
}

pub async fn download_images(
    urls: &[String],
    options: DownloadImagesOptions,
) -> Result<Vec<DownloadedImage>, String> {
    validate_options(&options)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(20))
        .build()
        .map_err(|error| format!("image download failed: {}", error))?;
    download_images_with(urls, options, move |request| {
        let client = client.clone();
        async move { fetch_with_reqwest(&client, request).await }
    })
    .await
}

async fn download_images_with<F, Fut>(
    urls: &[String],
    options: DownloadImagesOptions,
    fetch: F,
) -> Result<Vec<DownloadedImage>, String>
where
    F: Fn(FetchRequest) -> Fut,
    Fut: Future<Output = Result<FetchResponse, String>>,
{
    validate_options(&options)?;
    let mut images = Vec::new();
    for url in urls {
        assert_https_url(url)?;
        images.push(download_one(url, options.max_bytes, options.timeout_ms, &fetch).await?);
    }
    Ok(images)
}

fn validate_options(options: &DownloadImagesOptions) -> Result<(), String> {
    if options.max_bytes == 0 {
        return Err(format!(
            "maxBytes must be a positive number, got {}",
            options.max_bytes
        ));
    }
    if options.timeout_ms == 0 {
        return Err(format!(
            "timeoutMs must be a positive number, got {}",
            options.timeout_ms
        ));
    }
    Ok(())
}

fn build_request(url: &str) -> FetchRequest {
    FetchRequest {
        url: url.to_string(),
        method: "GET".to_string(),
        headers: vec![
            ("user-agent".to_string(), USER_AGENT.to_string()),
            ("referer".to_string(), REFERER.to_string()),
            ("accept".to_string(), ACCEPT.to_string()),
        ],
    }
}

async fn download_one<F, Fut>(
    url: &str,
    max_bytes: usize,
    timeout_ms: u64,
    fetch: &F,
) -> Result<DownloadedImage, String>
where
    F: Fn(FetchRequest) -> Fut,
    Fut: Future<Output = Result<FetchResponse, String>>,
{
    let label = format!("image download failed for {}", describe_url(url));
    let future = download_one_inner(url, max_bytes, &label, fetch);
    match tokio::time::timeout(Duration::from_millis(timeout_ms), future).await {
        Ok(result) => result,
        Err(_) => Err(format!("{}: timed out after {}ms", label, timeout_ms)),
    }
}

async fn download_one_inner<F, Fut>(
    url: &str,
    max_bytes: usize,
    label: &str,
    fetch: &F,
) -> Result<DownloadedImage, String>
where
    F: Fn(FetchRequest) -> Fut,
    Fut: Future<Output = Result<FetchResponse, String>>,
{
    let response = match fetch(build_request(url)).await {
        Ok(response) => response,
        Err(error) => return Err(format!("{}: request failed: {}", label, error)),
    };

    if !(200..300).contains(&response.status) {
        let status_text = if response.status_text.is_empty() {
            String::new()
        } else {
            format!(" {}", response.status_text)
        };
        return Err(format!(
            "{}: HTTP {}{}",
            label, response.status, status_text
        ));
    }

    let Some(mime_type) = normalize_content_type(response.content_type.as_deref()) else {
        return Err(format!(
            "{}: unsupported content type {}",
            label,
            response.content_type.as_deref().unwrap_or("(missing)")
        ));
    };

    let content_length = parse_content_length(response.content_length.as_deref());
    if let Some(content_length) = content_length {
        if content_length > max_bytes as f64 {
            return Err(format!(
                "{}: content-length {} exceeds the {} byte limit",
                label,
                js_number_string(content_length),
                max_bytes
            ));
        }
    }

    let bytes = read_body(response.body, max_bytes, label).await?;
    let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(DownloadedImage {
        url: url.to_string(),
        mime_type,
        data,
        byte_length: bytes.len(),
    })
}

async fn read_body(body: FetchBody, max_bytes: usize, label: &str) -> Result<Vec<u8>, String> {
    match body {
        FetchBody::Bytes(bytes) => {
            if bytes.len() > max_bytes {
                return Err(format!(
                    "{}: image exceeds the {} byte limit",
                    label, max_bytes
                ));
            }
            Ok(bytes)
        }
        FetchBody::Stream(mut stream) => {
            let mut chunks: Vec<Vec<u8>> = Vec::new();
            let mut total: usize = 0;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                if chunk.is_empty() {
                    continue;
                }
                total = total.saturating_add(chunk.len());
                if total > max_bytes {
                    return Err(format!(
                        "{}: image exceeds the {} byte limit",
                        label, max_bytes
                    ));
                }
                chunks.push(chunk);
            }
            let mut bytes = Vec::with_capacity(total);
            for chunk in chunks {
                bytes.extend_from_slice(&chunk);
            }
            Ok(bytes)
        }
    }
}

fn assert_https_url(raw: &str) -> Result<(), String> {
    let parsed = match Url::parse(raw) {
        Ok(parsed) => parsed,
        Err(_) => {
            return Err(format!(
                "image download failed: invalid URL {}",
                describe_url(raw)
            ))
        }
    };
    if parsed.scheme() != "https" {
        return Err(format!(
            "image download failed: only https URLs are supported, got {}",
            describe_parsed_url(&parsed)
        ));
    }
    Ok(())
}

fn describe_url(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(parsed) => describe_parsed_url(&parsed),
        Err(_) => "(invalid URL)".to_string(),
    }
}

fn describe_parsed_url(parsed: &Url) -> String {
    format!("{}{}", parsed.origin().ascii_serialization(), parsed.path())
}

fn normalize_content_type(value: Option<&str>) -> Option<String> {
    let value = value?;
    let mime_type = value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match mime_type.as_str() {
        "image/jpeg" | "image/png" | "image/webp" => Some(mime_type),
        _ => None,
    }
}

fn parse_content_length(value: Option<&str>) -> Option<f64> {
    let value = value?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: f64 = trimmed.parse().ok()?;
    if parsed.is_finite() && parsed >= 0.0 {
        Some(parsed)
    } else {
        None
    }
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
    value.to_string()
}

async fn fetch_with_reqwest(
    client: &reqwest::Client,
    request: FetchRequest,
) -> Result<FetchResponse, String> {
    let method =
        reqwest::Method::from_bytes(request.method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut builder = client.request(method, &request.url);
    for (name, value) in request.headers {
        builder = builder.header(name, value);
    }
    let response = builder.send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    let status_text = status.canonical_reason().unwrap_or("").to_string();
    let headers = response.headers();
    let content_type = headers
        .get(reqwest::header::CONTENT_TYPE)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    let content_length = headers
        .get(reqwest::header::CONTENT_LENGTH)
        .map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
    let stream = response.bytes_stream().map(|item| {
        item.map(|bytes| bytes.as_ref().to_vec())
            .map_err(|error| error.to_string())
    });
    let body: BodyStream = Box::pin(stream);
    Ok(FetchResponse {
        status: status.as_u16(),
        status_text,
        content_type,
        content_length,
        body: FetchBody::Stream(body),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    const JPEG_URL: &str = "https://img.alicdn.com/bao/uploaded/i2/a.jpg_.webp";
    const WEBP_URL: &str = "https://img.alicdn.com/bao/uploaded/i4/b.jpg_.webp";
    const JPEG_BYTES: [u8; 10] = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46];
    const WEBP_BYTES: [u8; 12] = [
        0x52, 0x49, 0x46, 0x46, 0x1a, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50,
    ];

    type BoxedFetch = Pin<Box<dyn Future<Output = Result<FetchResponse, String>> + Send>>;

    #[derive(Debug, Clone)]
    struct RecordedRequest {
        url: String,
        method: String,
        headers: Vec<(String, String)>,
    }

    fn stub_fetch<H>(
        handler: H,
    ) -> (
        impl Fn(FetchRequest) -> BoxedFetch + Clone,
        Arc<Mutex<Vec<RecordedRequest>>>,
    )
    where
        H: Fn(&str) -> BoxedFetch + Send + Sync + 'static,
    {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let calls_for_fetch = Arc::clone(&calls);
        let handler = Arc::new(handler);
        let fetch = move |request: FetchRequest| -> BoxedFetch {
            calls_for_fetch.lock().unwrap().push(RecordedRequest {
                url: request.url.clone(),
                method: request.method.clone(),
                headers: request.headers.clone(),
            });
            let handler = Arc::clone(&handler);
            let url = request.url;
            handler(&url)
        };
        (fetch, calls)
    }

    fn respond(response: FetchResponse) -> BoxedFetch {
        Box::pin(async move { Ok(response) })
    }

    fn stream_response(
        status: u16,
        status_text: &str,
        content_type: Option<&str>,
        content_length: Option<&str>,
        chunks: Vec<Vec<u8>>,
    ) -> FetchResponse {
        let stream = futures::stream::iter(chunks.into_iter().map(Ok::<Vec<u8>, String>));
        let body: BodyStream = Box::pin(stream);
        FetchResponse {
            status,
            status_text: status_text.to_string(),
            content_type: content_type.map(str::to_string),
            content_length: content_length.map(str::to_string),
            body: FetchBody::Stream(body),
        }
    }

    fn image_response(bytes: &[u8], content_type: Option<&str>) -> FetchResponse {
        stream_response(200, "", content_type, None, vec![bytes.to_vec()])
    }

    fn base64_of(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[tokio::test]
    async fn download_images_returns_base64_payloads_in_request_order_with_normalized_mime_types() {
        let (fetch, calls) = stub_fetch(|url| {
            if url == JPEG_URL {
                respond(stream_response(
                    200,
                    "",
                    Some("image/jpeg; charset=binary"),
                    None,
                    vec![JPEG_BYTES.to_vec()],
                ))
            } else {
                respond(stream_response(
                    200,
                    "",
                    Some("IMAGE/WEBP"),
                    None,
                    vec![WEBP_BYTES.to_vec()],
                ))
            }
        });
        let urls = vec![JPEG_URL.to_string(), WEBP_URL.to_string()];

        let images = download_images_with(&urls, DownloadImagesOptions::default(), &fetch)
            .await
            .unwrap();

        assert_eq!(images.len(), 2);
        assert_eq!(
            images
                .iter()
                .map(|image| image.url.as_str())
                .collect::<Vec<_>>(),
            vec![JPEG_URL, WEBP_URL]
        );
        assert_eq!(images[0].mime_type, "image/jpeg");
        assert_eq!(images[0].data, base64_of(&JPEG_BYTES));
        assert_eq!(images[0].byte_length, JPEG_BYTES.len());
        assert_eq!(images[1].mime_type, "image/webp");
        assert_eq!(images[1].data, base64_of(&WEBP_BYTES));
        assert_eq!(images[1].byte_length, WEBP_BYTES.len());

        let serialized = serde_json::to_value(&images[0]).unwrap();
        assert_eq!(serialized["mimeType"], "image/jpeg");
        assert_eq!(serialized["byteLength"], JPEG_BYTES.len());

        let calls = calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .map(|call| call.url.as_str())
                .collect::<Vec<_>>(),
            vec![JPEG_URL, WEBP_URL]
        );
        assert_eq!(calls[0].method, "GET");
        let header = |name: &str| {
            calls[0]
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert!(header("user-agent").unwrap().contains("Mozilla/5.0"));
        assert_eq!(header("referer"), Some("https://www.goofish.com/"));
        assert_eq!(
            header("accept"),
            Some("image/jpeg,image/png,image/webp,*/*;q=0.8")
        );
        assert!(calls[0]
            .headers
            .iter()
            .all(|(key, _)| !key.eq_ignore_ascii_case("cookie")
                && !key.eq_ignore_ascii_case("authorization")));
    }

    #[tokio::test]
    async fn download_images_returns_an_empty_array_without_fetching_when_given_no_urls() {
        let (fetch, calls) =
            stub_fetch(|_| respond(image_response(&JPEG_BYTES, Some("image/jpeg"))));

        let images = download_images_with(&[], DownloadImagesOptions::default(), &fetch)
            .await
            .unwrap();

        assert!(images.is_empty());
        assert_eq!(calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn download_images_rejects_non_https_urls_before_fetching() {
        let (fetch, calls) =
            stub_fetch(|_| respond(image_response(&JPEG_BYTES, Some("image/jpeg"))));

        let err = download_images_with(
            &["http://img.alicdn.com/bao/uploaded/i2/a.jpg".to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();
        assert!(err.contains("only https URLs are supported"));
        assert_eq!(
            err,
            "image download failed: only https URLs are supported, got http://img.alicdn.com/bao/uploaded/i2/a.jpg"
        );

        let err = download_images_with(
            &["not a url".to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();
        assert!(err.contains("invalid URL"));
        assert_eq!(err, "image download failed: invalid URL (invalid URL)");

        assert_eq!(calls.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn download_images_describes_urls_without_query_or_fragment() {
        let (fetch, _) = stub_fetch(|_| respond(image_response(&JPEG_BYTES, Some("image/jpeg"))));

        let err = download_images_with(
            &["http://example.com/path?token=secret#frag".to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();

        assert_eq!(
            err,
            "image download failed: only https URLs are supported, got http://example.com/path"
        );
        assert!(!err.contains("secret"));
    }

    #[tokio::test]
    async fn download_images_rejects_when_the_response_is_not_ok() {
        let (fetch, _) = stub_fetch(|_| {
            respond(stream_response(
                404,
                "Not Found",
                Some("image/jpeg"),
                None,
                vec![b"gone".to_vec()],
            ))
        });

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();
        assert!(err.contains("HTTP 404 Not Found"));

        let (fetch, _) = stub_fetch(|_| {
            respond(stream_response(
                500,
                "",
                Some("image/jpeg"),
                None,
                vec![b"nope".to_vec()],
            ))
        });
        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();
        assert!(
            err.ends_with(": HTTP 500"),
            "empty status text must not add a trailing space: {}",
            err
        );
    }

    #[tokio::test]
    async fn download_images_rejects_unsupported_or_missing_content_types() {
        let (html, _) = stub_fetch(|_| {
            respond(image_response(
                &JPEG_BYTES,
                Some("text/html; charset=utf-8"),
            ))
        });
        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &html,
        )
        .await
        .unwrap_err();
        assert!(err.contains("unsupported content type text/html"));
        assert!(err.contains("unsupported content type text/html; charset=utf-8"));

        let (missing, _) = stub_fetch(|_| respond(image_response(&JPEG_BYTES, None)));
        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &missing,
        )
        .await
        .unwrap_err();
        assert!(err.contains("unsupported content type"));
        assert!(err.contains("unsupported content type (missing)"));
    }

    #[tokio::test]
    async fn download_images_rejects_a_declared_content_length_above_the_byte_limit() {
        let (fetch, calls) = stub_fetch(|_| {
            respond(stream_response(
                200,
                "",
                Some("image/jpeg"),
                Some("4096"),
                vec![JPEG_BYTES.to_vec()],
            ))
        });

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 1024,
                timeout_ms: 15_000,
            },
            &fetch,
        )
        .await
        .unwrap_err();

        assert!(err.contains("content-length 4096 exceeds the 1024 byte limit"));
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn download_images_rejects_when_the_body_actually_exceeds_the_byte_limit() {
        let consumed = Arc::new(AtomicUsize::new(0));
        let consumed_for_handler = Arc::clone(&consumed);
        let (fetch, _) = stub_fetch(move |_| {
            let consumed = Arc::clone(&consumed_for_handler);
            let chunks = vec![vec![1u8, 2, 3], vec![4u8, 5, 6], vec![7u8, 8, 9, 10]];
            let stream = futures::stream::iter(chunks)
                .inspect(move |_| {
                    consumed.fetch_add(1, Ordering::SeqCst);
                })
                .map(Ok::<Vec<u8>, String>);
            let body: BodyStream = Box::pin(stream);
            respond(FetchResponse {
                status: 200,
                status_text: String::new(),
                content_type: Some("image/png".to_string()),
                content_length: None,
                body: FetchBody::Stream(body),
            })
        });

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 4,
                timeout_ms: 15_000,
            },
            &fetch,
        )
        .await
        .unwrap_err();

        assert!(err.contains("image exceeds the 4 byte limit"));
        assert_eq!(consumed.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn download_images_rejects_with_a_timeout_error_when_a_request_hangs() {
        let (fetch, _) =
            stub_fetch(|_| Box::pin(std::future::pending::<Result<FetchResponse, String>>()));

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 1024,
                timeout_ms: 20,
            },
            &fetch,
        )
        .await
        .unwrap_err();

        assert!(err.contains("timed out after 20ms"), "{}", err);
    }

    #[tokio::test]
    async fn download_images_timeout_also_covers_reading_the_body() {
        let (fetch, _) = stub_fetch(|_| {
            let stream = futures::stream::iter(vec![Ok::<Vec<u8>, String>(vec![1, 2, 3])])
                .chain(futures::stream::pending());
            let body: BodyStream = Box::pin(stream);
            respond(FetchResponse {
                status: 200,
                status_text: String::new(),
                content_type: Some("image/jpeg".to_string()),
                content_length: None,
                body: FetchBody::Stream(body),
            })
        });

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 1024,
                timeout_ms: 20,
            },
            &fetch,
        )
        .await
        .unwrap_err();

        assert!(err.contains("timed out after 20ms"), "{}", err);
    }

    #[tokio::test]
    async fn download_images_stops_at_the_first_failure_so_partial_results_are_not_returned() {
        let (fetch, calls) = stub_fetch(|url| {
            if url == JPEG_URL {
                respond(image_response(&JPEG_BYTES, Some("image/jpeg")))
            } else {
                respond(FetchResponse {
                    status: 500,
                    status_text: String::new(),
                    content_type: Some("image/jpeg".to_string()),
                    content_length: None,
                    body: FetchBody::Bytes(b"nope".to_vec()),
                })
            }
        });

        let err = download_images_with(
            &[JPEG_URL.to_string(), WEBP_URL.to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();

        assert!(err.contains("HTTP 500"));
        assert_eq!(
            calls
                .lock()
                .unwrap()
                .iter()
                .map(|call| call.url.as_str())
                .collect::<Vec<_>>(),
            vec![JPEG_URL, WEBP_URL]
        );
    }

    #[tokio::test]
    async fn download_images_validates_options_before_fetching() {
        let (fetch, calls) =
            stub_fetch(|_| respond(image_response(&JPEG_BYTES, Some("image/jpeg"))));

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 0,
                timeout_ms: 1_000,
            },
            &fetch,
        )
        .await
        .unwrap_err();
        assert_eq!(err, "maxBytes must be a positive number, got 0");

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 10,
                timeout_ms: 0,
            },
            &fetch,
        )
        .await
        .unwrap_err();
        assert_eq!(err, "timeoutMs must be a positive number, got 0");

        assert_eq!(calls.lock().unwrap().len(), 0);
        let defaults = DownloadImagesOptions::default();
        assert_eq!(defaults.max_bytes, 5 * 1024 * 1024);
        assert_eq!(defaults.timeout_ms, 15_000);
    }

    #[tokio::test]
    async fn download_images_wraps_transport_errors() {
        let (fetch, _) = stub_fetch(|_| Box::pin(async { Err("boom".to_string()) }));

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap_err();

        assert_eq!(
            err,
            "image download failed for https://img.alicdn.com/bao/uploaded/i2/a.jpg_.webp: request failed: boom"
        );
    }

    #[tokio::test]
    async fn download_images_reads_fallback_byte_bodies_and_enforces_the_limit() {
        let (fetch, _) = stub_fetch(|_| {
            respond(FetchResponse {
                status: 200,
                status_text: String::new(),
                content_type: Some("image/jpeg".to_string()),
                content_length: None,
                body: FetchBody::Bytes(JPEG_BYTES.to_vec()),
            })
        });

        let images = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions::default(),
            &fetch,
        )
        .await
        .unwrap();
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].byte_length, JPEG_BYTES.len());

        let err = download_images_with(
            &[JPEG_URL.to_string()],
            DownloadImagesOptions {
                max_bytes: 4,
                timeout_ms: 5_000,
            },
            &fetch,
        )
        .await
        .unwrap_err();
        assert!(err.contains("image exceeds the 4 byte limit"));
    }

    #[test]
    fn content_type_and_content_length_helpers_match_fetch_semantics() {
        assert_eq!(
            normalize_content_type(Some(" Image/JPEG ; charset=binary")).as_deref(),
            Some("image/jpeg")
        );
        assert_eq!(normalize_content_type(Some("image/gif")), None);
        assert_eq!(normalize_content_type(Some("")), None);
        assert_eq!(normalize_content_type(None), None);
        assert_eq!(parse_content_length(Some(" 4096 ")), Some(4096.0));
        assert_eq!(parse_content_length(Some("")), None);
        assert_eq!(parse_content_length(Some("nope")), None);
        assert_eq!(parse_content_length(Some("-1")), None);
        assert_eq!(parse_content_length(Some("Infinity")), None);
        assert_eq!(parse_content_length(None), None);
    }

    #[tokio::test]
    async fn public_download_images_entry_validates_without_touching_the_network() {
        let images = download_images(&[], DownloadImagesOptions::default())
            .await
            .unwrap();
        assert!(images.is_empty());

        let err = download_images(
            &["http://img.alicdn.com/bao/uploaded/i2/a.jpg?token=secret".to_string()],
            DownloadImagesOptions::default(),
        )
        .await
        .unwrap_err();
        assert!(err.contains("only https URLs are supported"), "{}", err);
        assert!(
            err.contains("got http://img.alicdn.com/bao/uploaded/i2/a.jpg"),
            "{}",
            err
        );
        assert!(!err.contains("secret"));
    }
}

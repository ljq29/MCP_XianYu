use base64::Engine;
use xianyu_mcp::xianyu::image::{download_images, DownloadImagesOptions};

#[tokio::test]
#[ignore = "requires public internet access; run with -- --ignored"]
async fn downloads_a_real_https_png_over_network() {
    let urls = vec!["https://avatars.githubusercontent.com/u/9919?v=4".to_string()];
    let images = download_images(&urls, DownloadImagesOptions::default())
        .await
        .expect("real HTTPS image download");
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].mime_type, "image/png");
    assert!(images[0].byte_length > 0);
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&images[0].data)
        .expect("valid base64");
    assert_eq!(decoded.len(), images[0].byte_length);
}

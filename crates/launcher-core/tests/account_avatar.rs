use launcher_core::accounts::avatar::skin_digest;

#[test]
fn extracts_only_a_canonical_mojang_digest() {
    let digest = "a".repeat(64);
    assert_eq!(
        skin_digest(&format!("http://textures.minecraft.net/texture/{digest}")),
        Some(digest.clone())
    );
    for url in [
        format!("https://textures.minecraft.net.example/texture/{digest}"),
        format!("https://textures.minecraft.net/texture/{digest}?secret=ignored"),
        format!("https://u@textures.minecraft.net/texture/{digest}"),
        "https://textures.minecraft.net/texture/abc".into(),
    ] {
        assert_eq!(skin_digest(&url), None);
    }
}

#[test]
fn a_valid_skin_is_reencoded_as_a_bounded_head() {
    use launcher_core::accounts::avatar::head_png;
    let body = skin_fixture();
    let head = head_png(&body).unwrap();
    let mut decoder = png::Decoder::new(std::io::Cursor::new(head))
        .read_info()
        .unwrap();
    let mut result = vec![0; decoder.output_buffer_size().unwrap()];
    let image = decoder.next_frame(&mut result).unwrap();
    assert_eq!((image.width, image.height), (8, 8));
    assert_eq!(&result[..4], &[27, 42, 55, 255]);
    assert!(head_png(b"not PNG").is_none());
    assert!(head_png(&vec![0; 1024 * 1024 + 1]).is_none());
}

fn skin_fixture() -> Vec<u8> {
    let mut pixels = vec![0; 64 * 64 * 4];
    let px = (8 * 64 + 8) * 4;
    pixels[px..px + 4].copy_from_slice(&[27, 42, 55, 255]);
    let mut body = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut body, 64, 64);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
    }
    body
}

#[tokio::test]
async fn the_texture_download_requires_a_matching_content_digest() {
    use launcher_core::accounts::{avatar::fetch, endpoints::Endpoints};
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    let body = skin_fixture();
    let mut digest = String::new();
    for byte in Sha256::digest(&body) {
        write!(digest, "{byte:02x}").unwrap();
    }
    let server = MockServer::start().await;
    let wrong = "f".repeat(64);
    for hash in [&digest, &wrong] {
        Mock::given(method("GET"))
            .and(path(format!("/texture/{hash}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
    }
    let endpoints = Endpoints::local_fixture(&server.uri()).unwrap();
    assert!(fetch(&endpoints.textures, &digest).await.is_some());
    assert!(fetch(&endpoints.textures, &wrong).await.is_none());
}

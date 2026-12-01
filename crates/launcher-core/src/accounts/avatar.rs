//! Fetch a content-addressed Mojang skin and re-encode only its head.

use std::io::Cursor;
use std::time::Duration;

use png::{BitDepth, ColorType, Decoder, Encoder, Limits, Transformations};
use sha2::{Digest, Sha256};
use url::Url;

use super::provider::bounded_body;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_DIMENSION: usize = 1024;
const TEXTURE_ORIGIN: &str = "textures.minecraft.net";

pub fn skin_digest(input: &str) -> Option<String> {
    let url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str() != Some(TEXTURE_ORIGIN)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let digest = url.path().strip_prefix("/texture/")?;
    valid_digest(digest).then(|| digest.to_owned())
}

fn valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

pub async fn fetch(texture_base: &Url, digest: &str) -> Option<Vec<u8>> {
    if !valid_digest(digest) {
        return None;
    }
    let url = texture_base.join(digest).ok()?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    let response = client.get(url).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = bounded_body(response, MAX_BYTES).await.ok()?;
    let ok = Sha256::digest(&bytes)
        .iter()
        .zip(digest.as_bytes().as_chunks::<2>().0)
        .all(|(byte, hex)| {
            std::str::from_utf8(hex)
                .ok()
                .and_then(|text| u8::from_str_radix(text, 16).ok())
                == Some(*byte)
        });
    if !ok {
        return None;
    }
    tokio::task::spawn_blocking(move || head_png(&bytes))
        .await
        .ok()
        .flatten()
}

pub fn head_png(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let mut decoder = Decoder::new_with_limits(
        Cursor::new(bytes),
        Limits {
            bytes: MAX_DIMENSION * MAX_DIMENSION * 5,
        },
    );
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let width = usize::try_from(reader.info().width).ok()?;
    let height = usize::try_from(reader.info().height).ok()?;
    if !(64..=MAX_DIMENSION).contains(&width)
        || width % 64 != 0
        || (height != width && height != width / 2)
    {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let output = reader.next_frame(&mut pixels).ok()?;
    let channels = output.color_type.samples();
    let dimension = width / 8;
    let mut head = Vec::with_capacity(dimension * dimension * 4);
    for y in dimension..dimension * 2 {
        for x in dimension..dimension * 2 {
            let pixel = |x| {
                let index = (y * width + x) * channels;
                rgba(output.color_type, pixels.get(index..index + channels)?)
            };
            head.extend_from_slice(&blend(pixel(x)?, pixel(x + 4 * dimension)?));
        }
    }
    let size = u32::try_from(dimension).ok()?;
    let mut png = Vec::new();
    {
        let mut encoder = Encoder::new(&mut png, size, size);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        encoder.write_header().ok()?.write_image_data(&head).ok()?;
    }
    Some(png)
}

fn rgba(color: ColorType, pixel: &[u8]) -> Option<[u8; 4]> {
    match (color, pixel) {
        (ColorType::Rgb, [r, g, b]) => Some([*r, *g, *b, 255]),
        (ColorType::Rgba, [r, g, b, a]) => Some([*r, *g, *b, *a]),
        (ColorType::Grayscale, [g]) => Some([*g, *g, *g, 255]),
        (ColorType::GrayscaleAlpha, [g, a]) => Some([*g, *g, *g, *a]),
        _ => None,
    }
}

fn blend(base: [u8; 4], overlay: [u8; 4]) -> [u8; 4] {
    let top = u32::from(overlay[3]) * 255;
    let bottom = u32::from(base[3]) * (255 - u32::from(overlay[3]));
    let total = top + bottom;
    if total == 0 {
        return [0; 4];
    }
    let channel = |index: usize| {
        u8::try_from((u32::from(overlay[index]) * top + u32::from(base[index]) * bottom) / total)
            .expect("weighted average fits in u8")
    };
    [
        channel(0),
        channel(1),
        channel(2),
        u8::try_from(total / 255).expect("alpha fits in u8"),
    ]
}

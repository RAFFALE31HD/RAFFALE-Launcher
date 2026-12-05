use std::io::Cursor;

use png::{Decoder, Encoder, Limits, Transformations};

pub(super) const COVER_LIMIT: usize = 2 * 1024 * 1024;

/// Decode a bounded static PNG and re-encode its pixels as a sanitized cover.
pub fn normalize_cover(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() > COVER_LIMIT {
        return None;
    }
    let mut decoder = Decoder::new_with_limits(
        Cursor::new(bytes),
        Limits {
            bytes: 8 * 1024 * 1024,
        },
    );
    decoder.set_transformations(Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.width > 1024 || info.height > 1024 || info.animation_control.is_some() {
        return None;
    }
    let size = reader.output_buffer_size()?;
    if size > 4 * 1024 * 1024 {
        return None;
    }
    let mut pixels = vec![0; size];
    let frame = reader.next_frame(&mut pixels).ok()?;
    reader.finish().ok()?;
    let mut output = Vec::new();
    {
        let mut encoder = Encoder::new(&mut output, frame.width, frame.height);
        encoder.set_color(frame.color_type);
        encoder.set_depth(frame.bit_depth);
        let mut writer = encoder.write_header().ok()?;
        writer
            .write_image_data(&pixels[..frame.buffer_size()])
            .ok()?;
        writer.finish().ok()?;
    }
    (output.len() <= COVER_LIMIT).then_some(output)
}

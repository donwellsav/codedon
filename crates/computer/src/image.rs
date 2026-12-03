//! PNG encoding and SHA-256 identity for window screenshots. Platform-independent: both the
//! Windows driver and the fake driver produce their screenshots through this module, so the bytes
//! the engine stores and the digest it reports are produced by one implementation.

use sha2::{Digest, Sha256};

/// Encode an RGBA8 buffer (top-down rows) as PNG.
pub(crate) fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 {
        return Err("the screenshot has a zero dimension".to_string());
    }
    let expected = usize::try_from(u64::from(width) * u64::from(height) * 4)
        .map_err(|_| "the screenshot is too large to address".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "the RGBA buffer is {} bytes; {width}x{height} needs {expected}",
            rgba.len()
        ));
    }
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("PNG header: {error}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|error| format!("PNG data: {error}"))?;
    }
    Ok(png_bytes)
}

/// SHA-256 (lower-case hex) of arbitrary bytes.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use super::{encode_png, sha256_hex};

    #[test]
    fn a_screenshot_is_a_real_png_with_a_stable_digest() {
        let rgba = vec![0x7Fu8; 4 * 4 * 4];
        let png_bytes = encode_png(4, 4, &rgba).expect("encode");
        // PNG signature: the bytes are a real image, not an opaque blob.
        assert_eq!(
            &png_bytes[..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        assert_eq!(sha256_hex(&png_bytes), sha256_hex(&png_bytes));
        assert_ne!(sha256_hex(&png_bytes), sha256_hex(&rgba));
        assert_eq!(
            encode_png(0, 4, &rgba).expect_err("zero width"),
            "the screenshot has a zero dimension"
        );
        assert!(encode_png(4, 4, &rgba[..4]).is_err());
    }
}

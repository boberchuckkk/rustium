//! `rustium-image` — PNG decoding into engine-neutral image data
//! (Phase 9, ADR-0017). The decoded RGBA8 pixels are straight-alpha
//! and match what both paint paths consume; no renderer or GPU type
//! appears in this crate.

use rustium_core::Error;

/// Version of the `rustium-image` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Decoded image: intrinsic size and row-major straight-alpha RGBA8
/// pixels (top-left origin, four bytes per pixel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageData {
    /// Intrinsic width in pixels.
    pub width: u32,
    /// Intrinsic height in pixels.
    pub height: u32,
    /// RGBA8 pixels, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

impl ImageData {
    /// Builds an image from raw RGBA8 bytes.
    ///
    /// # Errors
    /// Returns [`Error::Image`] when `pixels.len()` does not equal
    /// `width * height * 4`.
    pub fn from_rgba(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self, Error> {
        let expected = usize::try_from(width)
            .ok()
            .and_then(|width| width.checked_mul(usize::try_from(height).ok()?))
            .and_then(|count| count.checked_mul(4))
            .ok_or_else(|| Error::Image("image dimensions overflow".to_owned()))?;
        if pixels.len() != expected {
            return Err(Error::Image(format!(
                "image pixel buffer is {} bytes, expected {expected}",
                pixels.len()
            )));
        }
        Ok(Self {
            width,
            height,
            pixels,
        })
    }
}

/// Maximum accepted PNG side and pixel count. These limits prevent a
/// hostile header from forcing an unbounded allocation; larger images
/// are rejected explicitly (no silent downscale).
const MAX_DIMENSION: u32 = 8192;
const MAX_PIXELS: u64 = 64_000_000;

fn validate_dimensions(width: u32, height: u32) -> Result<(), Error> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::Image(format!(
            "PNG dimensions {width}x{height} exceed {MAX_DIMENSION} or are zero"
        )));
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(Error::Image(format!(
            "PNG {width}x{height} exceeds {MAX_PIXELS} pixels"
        )));
    }
    Ok(())
}

/// Decodes a PNG byte stream into straight-alpha RGBA8.
///
/// # Errors
/// Returns [`Error::Image`] for malformed PNG data or unsupported
/// color/depth combinations (only 8-bit RGB/RGBA/Grayscale are
/// converted; indexed PNG is expanded by the codec).
pub fn decode_png(bytes: &[u8]) -> Result<ImageData, Error> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder
        .read_info()
        .map_err(|error| Error::Image(format!("reading PNG header: {error}")))?;
    let info = reader.info().clone();
    validate_dimensions(info.width, info.height)?;
    let mut pixels = vec![0u8; info.width as usize * info.height as usize * 4];
    let output = reader
        .next_frame(&mut pixels)
        .map_err(|error| Error::Image(format!("decoding PNG pixels: {error}")))?;
    let converted = match output.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => {
            let bpp = 3usize;
            let mut rgba = Vec::with_capacity(info.width as usize * info.height as usize * 4);
            for y in 0..info.height as usize {
                for x in 0..info.width as usize {
                    let index = y * output.line_size + x * bpp;
                    rgba.extend_from_slice(&[
                        pixels[index],
                        pixels.get(index + 1).copied().unwrap_or(0),
                        pixels.get(index + 2).copied().unwrap_or(0),
                        255,
                    ]);
                }
            }
            rgba
        }
        png::ColorType::Grayscale | png::ColorType::GrayscaleAlpha => {
            return Err(Error::Image(
                "unexpected grayscale output after EXPAND".to_owned(),
            ));
        }
        png::ColorType::Indexed => {
            return Err(Error::Image(
                "unsupported PNG color type: Indexed".to_owned(),
            ));
        }
    };
    ImageData::from_rgba(info.width, info.height, converted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_rustium_core() {
        assert_eq!(VERSION, rustium_core::VERSION);
    }

    #[test]
    fn hostile_dimensions_are_rejected() {
        assert!(validate_dimensions(1, 1).is_ok());
        assert!(validate_dimensions(0, 1).is_err());
        assert!(validate_dimensions(MAX_DIMENSION + 1, 1).is_err());
        assert!(validate_dimensions(10_000, 10_000).is_err());
    }

    #[test]
    fn from_rgba_validates_size() {
        assert!(ImageData::from_rgba(2, 2, vec![0; 16]).is_ok());
        assert!(ImageData::from_rgba(2, 2, vec![0; 15]).is_err());
    }

    #[test]
    fn decode_known_1x1_rgba_png() {
        // 1x1 solid magenta PNG generated by the encoder in the
        // renderer's tests (same file format, independent path).
        let mut encoded = Vec::new();
        {
            let mut png_encoder = png::Encoder::new(&mut encoded, 1, 1);
            png_encoder.set_color(png::ColorType::Rgba);
            png_encoder.set_depth(png::BitDepth::Eight);
            let mut writer = png_encoder.write_header().expect("png header");
            writer
                .write_image_data(&[200, 10, 200, 128])
                .expect("png data");
        }
        let image = decode_png(&encoded).expect("decode");
        assert_eq!(image.width, 1);
        assert_eq!(image.height, 1);
        assert_eq!(image.pixels, vec![200, 10, 200, 128]);
    }
}

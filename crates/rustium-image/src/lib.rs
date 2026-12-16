//! `rustium-image` — PNG, JPEG and GIF decoding into engine-neutral
//! image data (Phase 9, ADR-0017; JPEG/GIF ADR-0066). The decoded
//! RGBA8 pixels are straight-alpha and match what both paint paths
//! consume; no renderer or GPU type appears in this crate.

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

/// Decodes an image of any supported format by sniffing its magic
/// bytes: PNG, JPEG (JFIF/EXIF/raw) or GIF (ADR-0066). Unknown or
/// malformed formats fail loudly; nothing is guessed.
///
/// # Errors
/// Returns [`Error::Image`] for an unrecognized format or a decode
/// failure inside the matching decoder.
pub fn decode_image(bytes: &[u8]) -> Result<ImageData, Error> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return decode_png(bytes);
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return decode_jpeg(bytes);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return decode_gif(bytes);
    }
    Err(Error::Image(
        "unrecognized image format (PNG, JPEG, GIF supported)".to_owned(),
    ))
}

/// Decodes a JPEG byte stream into straight-alpha RGBA8 (ADR-0066).
///
/// # Errors
/// Returns [`Error::Image`] for malformed data, unsupported color
/// spaces or dimensions beyond the shared [`MAX_DIMENSION`] limit.
pub fn decode_jpeg(bytes: &[u8]) -> Result<ImageData, Error> {
    let mut decoder = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    decoder
        .decode_headers()
        .map_err(|error| Error::Image(format!("reading JPEG header: {error}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| Error::Image("JPEG has no image info".to_owned()))?;
    let (width, height) = (u32::from(info.width), u32::from(info.height));
    validate_dimensions(width, height)?;
    let pixels = decoder
        .decode()
        .map_err(|error| Error::Image(format!("decoding JPEG pixels: {error}")))?;
    // zune-jpeg emits tightly packed samples; the buffer length tells
    // us the channel count unambiguously (1 = luma, 3 = RGB, 4 = RGBA).
    let samples = (width as usize) * (height as usize);
    let rgba = match pixels.len() {
        len if len == samples => luma_to_rgba(&pixels),
        len if len == samples * 3 => rgb_to_rgba(&pixels),
        len if len == samples * 4 => pixels,
        len => {
            return Err(Error::Image(format!(
                "unexpected JPEG output length {len} for {width}x{height}"
            )));
        }
    };
    ImageData::from_rgba(width, height, rgba)
}

/// Decodes the first frame of a GIF byte stream into straight-alpha
/// RGBA8 (ADR-0066). Animated GIFs render their first frame; the
/// remaining frames are ignored (animation is out of scope).
///
/// # Errors
/// Returns [`Error::Image`] for malformed data or dimensions beyond
/// the shared [`MAX_DIMENSION`] limit.
pub fn decode_gif(bytes: &[u8]) -> Result<ImageData, Error> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options
        .read_info(std::io::Cursor::new(bytes))
        .map_err(|error| Error::Image(format!("reading GIF header: {error}")))?;
    let frame = decoder
        .read_next_frame()
        .map_err(|error| Error::Image(format!("decoding GIF frame: {error}")))?
        .ok_or_else(|| Error::Image("GIF has no frames".to_owned()))?;
    let width = u32::from(frame.width);
    let height = u32::from(frame.height);
    validate_dimensions(width, height)?;
    let rgba = normalize_rgba(&frame.buffer, width, height)?;
    ImageData::from_rgba(width, height, rgba)
}

/// Expands 3-byte RGB rows (JPEG decodes with no row padding) to RGBA.
fn rgb_to_rgba(pixels: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixels.len() / 3 * 4);
    for chunk in pixels.as_chunks::<3>().0 {
        rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
    }
    rgba
}

/// Expands 1-byte grayscale to RGBA.
fn luma_to_rgba(pixels: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixels.len() * 4);
    for &value in pixels {
        rgba.extend_from_slice(&[value, value, value, 255]);
    }
    rgba
}

/// Ensures a decoder's buffer is exactly `width * height * 4` RGBA
/// bytes (the codecs emit tightly packed RGBA here).
fn normalize_rgba(buffer: &[u8], width: u32, height: u32) -> Result<Vec<u8>, Error> {
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|count| count.checked_mul(4))
        .ok_or_else(|| Error::Image("GIF dimensions overflow".to_owned()))?;
    if buffer.len() != expected {
        return Err(Error::Image(format!(
            "decoded image buffer is {} bytes, expected {expected}",
            buffer.len()
        )));
    }
    Ok(buffer.to_vec())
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

    /// A minimal 1×1 baseline JPEG (grayscale, all-gray), used to
    /// exercise the JPEG path without a JPEG encoder dependency.
    fn encode_tiny_jpeg() -> Vec<u8> {
        vec![
            255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 1, 1, 0, 96, 0, 96, 0, 0, 255, 219, 0,
            67, 0, 8, 6, 6, 7, 6, 5, 8, 7, 7, 7, 9, 9, 8, 10, 12, 20, 13, 12, 11, 11, 12, 25, 18,
            19, 15, 20, 29, 26, 31, 30, 29, 26, 28, 28, 32, 36, 46, 39, 32, 34, 44, 35, 28, 28, 40,
            55, 41, 44, 48, 49, 52, 52, 52, 31, 39, 57, 61, 56, 50, 60, 46, 51, 52, 50, 255, 192,
            0, 11, 8, 0, 1, 0, 1, 1, 1, 17, 0, 255, 196, 0, 20, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 9, 255, 196, 0, 20, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 255, 218, 0, 8, 1, 1, 0, 0, 63, 0, 42, 159, 255, 217,
        ]
    }

    /// A minimal 1×1 `GIF87a` (single black pixel) built byte-wise.
    fn encode_tiny_gif() -> Vec<u8> {
        let mut gif = Vec::new();
        gif.extend_from_slice(b"GIF87a");
        // Logical screen: 1x1, global color table (2 entries), black bg.
        gif.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0]);
        // Global color table: two colors.
        gif.extend_from_slice(&[0, 0, 0, 255, 255, 255]);
        // Image descriptor: 1x1 at (0,0), no local table.
        gif.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0]);
        // Minimal LZW: code size 2, one data sub-block, terminator.
        gif.extend_from_slice(&[2, 2, 0x44, 0x01, 0]);
        // Trailer.
        gif.push(0x3B);
        gif
    }

    #[test]
    fn sniffing_dispatches_by_magic_bytes() {
        // A JPEG is detected and decoded; a truncated JPEG fails loudly.
        let jpeg = encode_tiny_jpeg();
        assert!(decode_image(&jpeg).is_ok());
        assert!(decode_image(&jpeg[..8]).is_err());
        // GIF (encoded by the sibling test) round-trips.
        let gif = encode_tiny_gif();
        assert!(decode_image(&gif).is_ok());
        // Unknown bytes fail loudly, never guessed.
        let error = decode_image(b"not an image").unwrap_err();
        assert!(error.to_string().contains("unrecognized"), "{error}");
    }

    #[test]
    fn jpeg_decodes_to_rgba() {
        let image = decode_jpeg(&encode_tiny_jpeg()).expect("decode jpeg");
        assert_eq!(image.width, 1);
        assert_eq!(image.height, 1);
        assert_eq!(image.pixels.len(), 4);
    }

    #[test]
    fn gif_decodes_first_frame_to_rgba() {
        let image = decode_gif(&encode_tiny_gif()).expect("decode gif");
        assert_eq!(image.width, 1);
        assert_eq!(image.height, 1);
        assert_eq!(image.pixels.len(), 4);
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

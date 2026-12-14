//! `rustium-renderer` — display list consumption and painting.
//!
//! This crate takes the display list produced by layout and paints it.
//!
//! **Owns**
//! - The software raster ([`Raster`]) and PNG encoding of painted
//!   output.
//! - The GPU compositor ([`GpuRenderer`], ADR-0010): a `wgpu` compute
//!   shader painting display lists with the software raster's exact
//!   integer math, plus surface presentation.
//!
//! **Non-goals**
//! - Computing layout or styles; the renderer is a consumer of geometry,
//!   never a producer.
//! - Font data or glyph rasterization (that is `rustium-text`, ADR-0009):
//!   the renderer blits the coverage buffers `rustium-text` produces.
//! - Windowing/OS surface creation details (that is `rustium-platform`;
//!   the GPU path only consumes the [`rustium_platform::WindowHost`]
//!   trait).
//!
//! Phase 5 status: the software raster remains the deterministic default
//! test path (ADR-0005). The GPU path ([`GpuRenderer`]) consumes the
//! same display list and produces byte-identical pixels — pinned by the
//! GPU parity tests — and can present on a live window.

// The rasterizer converts between pixel indices (u32/usize) and
// CSS-pixel f32 geometry. Coordinates are bounded by the canvas size
// (well within f32's exact-integer range), so casting is the honest
// primitive here; determinism is pinned by the golden-image tests.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use rustium_core::{Error, Result};
use rustium_layout::{Color, DisplayItem, DisplayList, Rect, Size};
use rustium_text::{RasterizedGlyph, advance, font};

pub mod gpu;

pub use gpu::{GpuFrame, GpuRenderer};

/// Version of the `rustium-renderer` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Rasterizes one `DisplayItem::Vector` into image data sized to its
/// rect, using the shared `rustium-svg` rasterizer (ADR-0051). Both
/// paint backends blit the result through the image path — the same
/// CPU-rasterize-then-blit pattern the glyph atlas uses — so vector
/// output is byte-identical across backends by construction.
/// Oversized or degenerate rects yield a 1x1 transparent image
/// (paints nothing) instead of failing the frame.
pub(crate) fn vector_image(
    rect: Rect,
    paths: &[rustium_svg::VectorPath],
) -> rustium_image::ImageData {
    let transparent = || {
        rustium_image::ImageData::from_rgba(1, 1, vec![0, 0, 0, 0])
            .expect("1x1 RGBA is always valid")
    };
    if !rect.w.is_finite() || !rect.h.is_finite() || rect.w <= 0.0 || rect.h <= 0.0 {
        return transparent();
    }
    let width = rect.w.ceil() as u32;
    let height = rect.h.ceil() as u32;
    let pixels = rustium_svg::rasterize(paths, width, height, (rect.x, rect.y));
    if pixels.len() != (u64::from(width) * u64::from(height) * 4) as usize {
        // Oversized (rasterizer ceiling): paint nothing, loudly
        // bounded — never a partial buffer.
        return transparent();
    }
    rustium_image::ImageData::from_rgba(width, height, pixels).unwrap_or_else(|_| transparent())
}

/// The color the canvas is initialized with (browsers paint the initial
/// containing block white when nothing else is specified).
const CANVAS_BACKGROUND: (u8, u8, u8) = (255, 255, 255);

/// An RGBA-8 raster with straight (non-premultiplied) alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raster {
    width: u32,
    height: u32,
    /// RGBA bytes, row-major, top-left origin.
    pixels: Vec<u8>,
}

impl Raster {
    /// Creates a raster filled with [`CANVAS_BACKGROUND`].
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let mut pixels = vec![0; usize::try_from(width * height).unwrap_or(0) * 4];
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[..3].copy_from_slice(&[
                CANVAS_BACKGROUND.0,
                CANVAS_BACKGROUND.1,
                CANVAS_BACKGROUND.2,
            ]);
            pixel[3] = 255;
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// The raster width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// The raster height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// The RGBA pixel bytes (row-major, top-left origin).
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Blends `color` (source-over) into one pixel. Negative or
    /// out-of-bounds coordinates are clipped.
    fn blend_pixel(&mut self, x: i64, y: i64, color: Color) {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return;
        }
        let index = ((y * i64::from(self.width) + x) as usize) * 4;
        let pixel = &mut self.pixels[index..index + 4];
        let alpha = u32::from(color.a);
        if alpha == 255 {
            pixel[..3].copy_from_slice(&[color.r, color.g, color.b]);
        } else if alpha > 0 {
            let inv = 255 - alpha;
            for (channel, value) in pixel[..3].iter_mut().zip([color.r, color.g, color.b]) {
                *channel = ((u32::from(*channel) * inv + u32::from(value) * alpha) / 255) as u8;
            }
        }
        pixel[3] = pixel[3].max(color.a);
    }

    /// Fills a rectangle with source-over alpha blending, clipped to the
    /// raster bounds. Fractional coordinates are rounded outward to pixel
    /// bounds (Phase 1 has no sub-pixel rasterization).
    pub fn fill_rect(&mut self, rect: Rect, color: Color) {
        if color.a == 0 || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let left = rect.x.floor().max(0.0) as u32;
        let top = rect.y.floor().max(0.0) as u32;
        let right = (rect.x + rect.w).ceil().min(self.width as f32) as u32;
        let bottom = (rect.y + rect.h).ceil().min(self.height as f32) as u32;
        for y in top..bottom {
            for x in left..right {
                self.blend_pixel(i64::from(x), i64::from(y), color);
            }
        }
    }

    /// Draws a text run with the embedded real font: each character's
    /// rasterized glyph coverage is blended over the raster, scaled
    /// coverage-by-coverage (anti-aliasing), positioned relative to
    /// `baseline_y`. Characters without glyphs (outside the font's
    /// coverage) paint nothing but advance their measured advance.
    pub fn draw_text(&mut self, x: f32, baseline_y: f32, text: &str, color: Color, font_size: f32) {
        let system_font = font();
        let mut pen_x = x;
        for character in text.chars() {
            let coverage: Option<RasterizedGlyph> = system_font.rasterize(character, font_size);
            if let Some(glyph) = coverage {
                let base_x = pen_x + glyph.offset_x;
                let base_y = baseline_y + glyph.offset_y;
                for (row, columns) in glyph
                    .coverage
                    .chunks_exact(glyph.width as usize)
                    .enumerate()
                {
                    let pixel_y = base_y + row as f32;
                    for (column, &value) in columns.iter().enumerate() {
                        if value == 0 {
                            continue;
                        }
                        // Glyph coverage modulates the text alpha.
                        let alpha = (u32::from(value) * u32::from(color.a) / 255) as u8;
                        if alpha == 0 {
                            continue;
                        }
                        self.blend_pixel(
                            (base_x + column as f32).round() as i64,
                            pixel_y.round() as i64,
                            Color {
                                r: color.r,
                                g: color.g,
                                b: color.b,
                                a: alpha,
                            },
                        );
                    }
                }
            }
            // Missing glyphs advance their measured advance (zero), so
            // the pen position always matches the layout's measurement.
            pen_x += advance(character, font_size);
        }
    }

    /// Paints a display list onto a canvas.
    ///
    /// Maximum canvas side accepted by the software raster. Larger
    /// viewports are rejected by [`Self::try_paint`] instead of causing
    /// an unbounded allocation.
    pub const MAX_CANVAS_DIMENSION: u32 = 16_384;

    /// Paints `list` with explicit validation of hostile viewport sizes.
    ///
    /// # Errors
    /// Returns [`Error::Io`] when the requested canvas is larger than
    /// [`Self::MAX_CANVAS_DIMENSION`] or its dimensions are not finite.
    pub fn try_paint(list: &DisplayList, viewport: Size) -> Result<Self> {
        if !viewport.width.is_finite()
            || !viewport.height.is_finite()
            || !list.size.width.is_finite()
            || !list.size.height.is_finite()
        {
            return Err(Error::Io("canvas dimensions are not finite".to_owned()));
        }
        let raw_width = viewport.width.max(list.size.width).max(0.0);
        let raw_height = viewport.height.max(list.size.height).max(0.0);
        if raw_width > Self::MAX_CANVAS_DIMENSION as f32
            || raw_height > Self::MAX_CANVAS_DIMENSION as f32
        {
            return Err(Error::Io(format!(
                "canvas {raw_width}x{raw_height} exceeds the 16384px limit"
            )));
        }
        Ok(Self::paint(list, viewport))
    }

    /// The canvas is `viewport.width x max(viewport.height, list.height)`
    /// so nothing the layout produced is lost.
    #[must_use]
    pub fn paint(list: &DisplayList, viewport: Size) -> Self {
        let width = viewport.width.max(0.0) as u32;
        let height = viewport.height.max(list.size.height).max(0.0) as u32;
        let mut raster = Self::new(width, height);
        for item in &list.items {
            match item {
                DisplayItem::Rect { rect, color } => raster.fill_rect(*rect, *color),
                DisplayItem::Image { rect, image } => raster.draw_image(*rect, image),
                DisplayItem::Vector { rect, paths } => {
                    let image = vector_image(*rect, paths);
                    raster.draw_image(*rect, &image);
                }
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    color,
                    font_size,
                } => {
                    raster.draw_text(*x, *y, text, *color, *font_size);
                }
            }
        }
        raster
    }

    /// Draws a decoded RGBA8 image with source-over integer blending
    /// (ADR-0017). Bounds use the same rounding as [`Self::fill_rect`].
    pub fn draw_image(&mut self, rect: Rect, image: &rustium_image::ImageData) {
        let left = rect.x.floor().max(0.0) as u32;
        let top = rect.y.floor().max(0.0) as u32;
        let right = (rect.x + rect.w).ceil().min(self.width as f32) as u32;
        let bottom = (rect.y + rect.h).ceil().min(self.height as f32) as u32;
        for y in top..bottom {
            for x in left..right {
                let source_x = x - left;
                let source_y = y - top;
                if source_x >= image.width || source_y >= image.height {
                    continue;
                }
                let index = (source_y as usize * image.width as usize + source_x as usize) * 4;
                let color = Color {
                    r: image.pixels[index],
                    g: image.pixels[index + 1],
                    b: image.pixels[index + 2],
                    a: image.pixels[index + 3],
                };
                self.blend_pixel(i64::from(x), i64::from(y), color);
            }
        }
    }

    /// Encodes the raster as a PNG image (RGBA, 8-bit).
    ///
    /// # Errors
    /// Returns [`Error::Png`] if the PNG encoder reports a failure.
    pub fn encode_png(&self) -> Result<Vec<u8>> {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|err| Error::Png(err.to_string()))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|err| Error::Png(err.to_string()))?;
        }
        Ok(png_bytes)
    }

    /// Writes the raster to a PNG file.
    ///
    /// # Errors
    /// Returns [`Error::Io`] on filesystem failures and [`Error::Png`] on
    /// encoding failures.
    pub fn write_png(&self, path: &std::path::Path) -> Result<()> {
        let bytes = self.encode_png()?;
        std::fs::write(path, bytes).map_err(|err| Error::Io(err.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_pixel(raster: &Raster, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let index = ((y * raster.width() + x) * 4) as usize;
        let p = &raster.pixels()[index..index + 4];
        (p[0], p[1], p[2], p[3])
    }

    #[test]
    fn canvas_starts_white_and_opaque() {
        let raster = Raster::new(4, 3);
        assert_eq!(solid_pixel(&raster, 0, 0), (255, 255, 255, 255));
        assert_eq!(solid_pixel(&raster, 3, 2), (255, 255, 255, 255));
    }

    #[test]
    fn hostile_viewport_is_rejected_without_allocation() {
        let list = DisplayList::default();
        let error = Raster::try_paint(
            &list,
            Size {
                width: 1_000_000.0,
                height: 1_000_000.0,
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("exceeds"), "{error}");
        let nan = Raster::try_paint(
            &list,
            Size {
                width: f32::NAN,
                height: 10.0,
            },
        )
        .unwrap_err();
        assert!(nan.to_string().contains("finite"), "{nan}");
    }

    #[test]
    fn fill_rect_paints_and_clips() {
        let mut raster = Raster::new(10, 10);
        raster.fill_rect(
            Rect {
                x: 2.0,
                y: 2.0,
                w: 4.0,
                h: 3.0,
            },
            Color {
                r: 10,
                g: 20,
                b: 30,
                a: 255,
            },
        );
        assert_eq!(solid_pixel(&raster, 2, 2), (10, 20, 30, 255));
        assert_eq!(solid_pixel(&raster, 5, 4), (10, 20, 30, 255));
        // Outside the rect: untouched.
        assert_eq!(solid_pixel(&raster, 6, 2), (255, 255, 255, 255));
        assert_eq!(solid_pixel(&raster, 1, 2), (255, 255, 255, 255));
        // Clipped to bounds without panicking.
        raster.fill_rect(
            Rect {
                x: 8.0,
                y: 8.0,
                w: 10.0,
                h: 10.0,
            },
            Color {
                r: 1,
                g: 2,
                b: 3,
                a: 255,
            },
        );
        assert_eq!(solid_pixel(&raster, 9, 9), (1, 2, 3, 255));
    }

    #[test]
    fn alpha_blends_source_over() {
        let mut raster = Raster::new(1, 1);
        raster.fill_rect(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            Color {
                r: 0,
                g: 0,
                b: 0,
                a: 128,
            },
        );
        // 255 * (255-128)/255 + 0 * 128/255 ~= 127.
        let (r, g, b, a) = solid_pixel(&raster, 0, 0);
        assert_eq!((r, g, b), (127, 127, 127));
        assert_eq!(a, 255);
    }

    #[test]
    fn text_drawing_is_deterministic_and_visible() {
        let paint = |text: &str| {
            let mut raster = Raster::new(80, 30);
            raster.draw_text(2.0, 22.0, text, Color::BLACK, 16.0);
            raster
        };
        let a = paint("Hi");
        let b = paint("Hi");
        assert_eq!(a, b);
        // Something was drawn (not all background).
        assert!(a.pixels().as_chunks::<4>().0.iter().any(|p| p[0] == 0));
        // Anti-aliasing: some pixel is partially covered, but opaque.
        assert!(
            a.pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] > 0 && p[0] < 255 && p[3] == 255)
        );
        // Glyphs sit on the baseline: the top rows stay untouched.
        assert!(
            !a.pixels()[..(a.width() as usize) * 8 * 4]
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] == 0)
        );
        // Characters without glyphs paint nothing but still advance the
        // pen: the second glyph lands where it would have without the
        // first.
        let with_missing = paint("\u{4e2d}i");
        let without = paint("i");
        let first_ink = |raster: &Raster| {
            raster
                .pixels()
                .as_chunks::<4>()
                .0
                .iter()
                .position(|p| p[0] == 0)
                .expect("ink exists")
        };
        assert_eq!(first_ink(&with_missing), first_ink(&without));
    }

    #[test]
    fn text_clips_at_raster_edges() {
        let mut raster = Raster::new(10, 10);
        // Draw far outside the raster; must not panic.
        raster.draw_text(-50.0, -50.0, "Hi", Color::BLACK, 16.0);
        raster.draw_text(500.0, 500.0, "Hi", Color::BLACK, 16.0);
    }

    #[test]
    fn png_roundtrip_shape() {
        let raster = Raster::new(3, 2);
        let png = raster.encode_png().expect("encode");
        assert!(png.len() > 8);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    }
}

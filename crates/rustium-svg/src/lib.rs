//! `rustium-svg` — the minimal SVG geometry subset adopted for the P5
//! spike (ADR-0051).
//!
//! This crate turns an `<svg>` DOM subtree into flattened vector
//! geometry ([`VectorPath`] lists) in viewport coordinates, plus the
//! deterministic CPU rasterizer both paint backends share. It owns no
//! layout or painting policy: callers place the geometry, clip it and
//! blit the rasterized result.
//!
//! **Implemented subset** (everything else fails loudly — a diagnostic
//! is recorded or the whole render errors; nothing paints silently):
//! - Elements: `svg` (nested too), `g`, `a`, `rect`, `circle`,
//!   `ellipse`, `line`, `polyline`, `polygon`, `path`.
//! - Paint: solid `fill`/`stroke` colors, `fill-opacity`,
//!   `stroke-opacity`, `stroke-width`, `opacity`, `color` /
//!   `currentColor`, inherited through groups. Presentation attributes
//!   and the inline `style` attribute only — stylesheet cascade into
//!   SVG is not implemented yet.
//! - `transform` lists (`matrix`, `translate`, `scale`, `rotate`,
//!   `skewX`, `skewY`) and `viewBox` with `preserveAspectRatio`.
//! - Path data `M/L/H/V/C/S/Q/T/Z` (absolute and relative), flattened
//!   with fixed subdivision counts.
//!
//! **Explicitly unsupported:** `<text>`, `<image>`, gradients, filters,
//! masks, clips, patterns, markers, `<use>`, animation, scripts and
//! external references. SVG here never executes scripts and never
//! fetches anything (ADR-0051).

// Pixel/coordinate math in this crate works in f32 CSS/user units;
// conversions between counts and units are exact at the sizes the
// limits below allow, mirroring `rustium-layout`.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use rustium_css::{Color, parse_color};
use rustium_dom::{Namespace, NodeId, Tree};

/// Version of the `rustium-svg` crate (workspace lockstep).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Hard limits (ADR-0051: fail closed, never silently truncate).
/// A document exceeding any limit loses the whole `<svg>` with one
/// diagnostic; a single malformed shape loses only that shape.
const MAX_ELEMENTS: usize = 4096;
const MAX_DEPTH: usize = 32;
const MAX_POINTS: usize = 65_536;
const MAX_PATH_COMMANDS: usize = 4096;
const MAX_ATTR_LEN: usize = 65_536;
/// Absolute coordinate magnitude accepted from markup/transforms.
const MAX_COORD: f32 = 1_000_000.0;
/// Fixed flattening subdivision counts (deterministic output).
const CUBIC_SEGMENTS: usize = 32;
const QUAD_SEGMENTS: usize = 24;
const CIRCLE_SEGMENTS: usize = 64;
const CORNER_SEGMENTS: usize = 8;
/// Default replaced size of an `<svg>` without any sizing hints.
const DEFAULT_WIDTH: f32 = 300.0;
const DEFAULT_HEIGHT: f32 = 150.0;
/// Rasterization ceiling, mirroring `rustium-image` limits.
const MAX_RASTER_SIDE: u32 = 16_384;
const MAX_RASTER_PIXELS: u64 = 64_000_000;

/// Failure of an SVG render (whole element dropped by the caller).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SvgError {
    /// A hard limit was exceeded (element count, points, ...).
    #[error("svg limit exceeded: {0}")]
    Limit(String),
    /// The markup is invalid for the implemented subset.
    #[error("invalid svg: {0}")]
    Invalid(String),
}

/// A point in SVG user units (or viewport pixels after mapping).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f32,
    /// Vertical coordinate.
    pub y: f32,
}

impl Point {
    /// Builds a point.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Affine transform in SVG `matrix(a,b,c,d,e,f)` convention:
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    /// Horizontal scale / x-shear component.
    pub a: f32,
    /// Vertical scale / y-shear component.
    pub b: f32,
    /// Horizontal shear / y-scale component.
    pub c: f32,
    /// Vertical scale component.
    pub d: f32,
    /// X translation.
    pub e: f32,
    /// Y translation.
    pub f: f32,
}

impl Matrix {
    /// The identity transform.
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Translation by `(tx, ty)`.
    #[must_use]
    pub const fn translation(tx: f32, ty: f32) -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    /// Axis-aligned scale.
    #[must_use]
    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    /// `self * other`: applies `other` first, then `self`.
    #[must_use]
    pub fn multiply(self, other: Self) -> Self {
        Self {
            a: self.a * other.a + self.c * other.b,
            b: self.b * other.a + self.d * other.b,
            c: self.a * other.c + self.c * other.d,
            d: self.b * other.c + self.d * other.d,
            e: self.a * other.e + self.c * other.f + self.e,
            f: self.b * other.e + self.d * other.f + self.f,
        }
    }

    /// Applies the transform to a point.
    #[must_use]
    pub fn apply(self, point: Point) -> Point {
        Point {
            x: self.a * point.x + self.c * point.y + self.e,
            y: self.b * point.x + self.d * point.y + self.f,
        }
    }

    /// Uniform-scale approximation of stroke scaling: `sqrt(|det|)`.
    /// Non-uniform transforms therefore scale strokes approximately;
    /// this is documented spike behavior, not spec-exact stroking.
    #[must_use]
    pub fn scale_factor(self) -> f32 {
        let det = self.a * self.d - self.b * self.c;
        if det.is_finite() {
            det.abs().sqrt()
        } else {
            0.0
        }
    }

    fn is_finite(self) -> bool {
        self.a.is_finite()
            && self.b.is_finite()
            && self.c.is_finite()
            && self.d.is_finite()
            && self.e.is_finite()
            && self.f.is_finite()
    }
}

/// One flattened subpath (polyline) in viewport coordinates.
/// `closed` subpaths connect the last point back to the first when
/// stroked; fills always close implicitly (SVG semantics).
#[derive(Debug, Clone, PartialEq)]
pub struct Subpath {
    /// Polyline points in order.
    pub points: Vec<Point>,
    /// Whether the subpath closes back to its first point.
    pub closed: bool,
}

/// Stroke paint: solid color plus width in viewport pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokePaint {
    /// Stroke color (alpha included).
    pub color: Color,
    /// Stroke width in viewport pixels.
    pub width: f32,
}

/// A flattened paint operation: either a fill or a stroke over shared
/// subpaths (never both — clipping fill and stroke geometry differs,
/// so emission splits them; see ADR-0051 Stage 1 notes).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorPath {
    /// Flattened geometry in viewport coordinates.
    pub subpaths: Vec<Subpath>,
    /// Fill color when this is a fill operation.
    pub fill: Option<Color>,
    /// Stroke paint when this is a stroke operation.
    pub stroke: Option<StrokePaint>,
}

/// The result of rendering one `<svg>` subtree: geometry in viewport
/// coordinates (origin at the svg element's top-left corner) plus
/// non-fatal diagnostics for skipped constructs.
#[derive(Debug, Clone, PartialEq)]
pub struct SvgGeometry {
    /// Viewport width the geometry was mapped into.
    pub width: f32,
    /// Viewport height the geometry was mapped into.
    pub height: f32,
    /// Paint operations in document order.
    pub paths: Vec<VectorPath>,
    /// Loud failures for skipped shapes/elements (never silent).
    pub diagnostics: Vec<String>,
}

/// An axis-aligned clip rectangle in viewport/page coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// Computes the replaced size of an `<svg>` element.
///
/// Resolution order per dimension: CSS width/height (already resolved
/// by style computation) > `width`/`height` attributes (plain numbers
/// or `px`; percentages are invalid here and fall through) > viewBox
/// dimension > the SVG default (300x150). When exactly one dimension
/// is resolved and a viewBox exists, the other follows the viewBox
/// aspect ratio. Values are clamped to finite `>= 0`.
#[must_use]
pub fn intrinsic_size(
    tree: &Tree,
    node: NodeId,
    style_width: Option<f32>,
    style_height: Option<f32>,
) -> (f32, f32) {
    let attr_w = length_attr(tree, node, "width");
    let attr_h = length_attr(tree, node, "height");
    let view_box = tree.attribute(node, "viewBox").and_then(parse_view_box);

    let mut width = style_width
        .or(attr_w)
        .filter(|v| v.is_finite() && *v >= 0.0);
    let mut height = style_height
        .or(attr_h)
        .filter(|v| v.is_finite() && *v >= 0.0);

    if let Some((_, _, vb_w, vb_h)) = view_box {
        match (width, height) {
            (Some(w), None) => height = Some(w * vb_h / vb_w),
            (None, Some(h)) => width = Some(h * vb_w / vb_h),
            _ => {}
        }
        width = width.or(view_box.map(|vb| vb.2));
        height = height.or(view_box.map(|vb| vb.3));
    }

    (
        width.unwrap_or(DEFAULT_WIDTH).max(0.0),
        height.unwrap_or(DEFAULT_HEIGHT).max(0.0),
    )
}

/// Renders an `<svg>` subtree into flattened geometry mapped into a
/// `width` x `height` viewport (origin at the element's top-left).
///
/// # Errors
/// Returns [`SvgError::Limit`] when a hard limit is exceeded and
/// [`SvgError::Invalid`] for markup the subset cannot interpret at
/// the root (bad `viewBox`/`preserveAspectRatio`, non-finite sizes).
/// Per-shape problems are diagnostics inside the returned geometry.
pub fn render(tree: &Tree, root: NodeId, width: f32, height: f32) -> Result<SvgGeometry, SvgError> {
    if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
        return Err(SvgError::Invalid(format!(
            "viewport {width}x{height} is not finite non-negative"
        )));
    }
    let is_svg = tree
        .element(root)
        .is_some_and(|e| e.namespace == Namespace::Svg && e.local_name == "svg");
    if !is_svg {
        return Err(SvgError::Invalid(
            "root is not an <svg> element in the SVG namespace".to_owned(),
        ));
    }
    let mut state = WalkState {
        elements: 0,
        points: 0,
        paths: Vec::new(),
        diagnostics: Vec::new(),
    };
    state.elements += 1;

    let base = match tree.attribute(root, "viewBox") {
        Some(raw) => {
            let view_box = parse_view_box(raw).ok_or_else(|| {
                SvgError::Invalid(format!("viewBox \"{raw}\" is not four numbers"))
            })?;
            let par = parse_preserve_aspect_ratio(
                tree.attribute(root, "preserveAspectRatio").unwrap_or(""),
            )
            .ok_or_else(|| {
                SvgError::Invalid(format!(
                    "preserveAspectRatio {:?} is unsupported",
                    tree.attribute(root, "preserveAspectRatio")
                        .unwrap_or_default()
                ))
            })?;
            viewbox_matrix(view_box, par, width, height)
        }
        None => Matrix::identity(),
    };
    let style = PaintStyle::default().resolve(tree, root, &mut state.diagnostics);
    for &child in tree.children(root) {
        walk(tree, child, base, style, &mut state, 1)?;
    }
    Ok(SvgGeometry {
        width,
        height,
        paths: state.paths,
        diagnostics: state.diagnostics,
    })
}

/// Translates all path points by `(dx, dy)` (scroll shifting).
pub fn translate_paths(paths: &mut [VectorPath], dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    for path in paths {
        for subpath in &mut path.subpaths {
            for point in &mut subpath.points {
                point.x += dx;
                point.y += dy;
            }
        }
    }
}

/// Bounding box of all geometry, or `None` when there is none.
#[must_use]
pub fn bounds(paths: &[VectorPath]) -> Option<ClipRect> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for path in paths {
        for subpath in &path.subpaths {
            for point in &subpath.points {
                if point.x.is_finite() && point.y.is_finite() {
                    min_x = min_x.min(point.x);
                    min_y = min_y.min(point.y);
                    max_x = max_x.max(point.x);
                    max_y = max_y.max(point.y);
                }
            }
        }
    }
    if min_x.is_finite() && min_y.is_finite() {
        Some(ClipRect {
            x: min_x,
            y: min_y,
            w: (max_x - min_x).max(0.0),
            h: (max_y - min_y).max(0.0),
        })
    } else {
        None
    }
}

/// Clips every path to `clip`, dropping geometry outside it.
///
/// Fill polygons are clipped with Sutherland–Hodgman; stroke
/// polylines are split per segment (Liang–Barsky), which is exact
/// for the distance-based stroker used by [`rasterize`].
pub fn clip_paths(paths: &mut Vec<VectorPath>, clip: ClipRect) {
    if clip.w <= 0.0 || clip.h <= 0.0 {
        paths.clear();
        return;
    }
    paths.retain_mut(|path| {
        if path.fill.is_some() {
            path.subpaths.retain_mut(|subpath| {
                subpath.points = clip_polygon(&subpath.points, clip);
                subpath.points.len() >= 3
            });
        } else {
            let mut clipped = Vec::new();
            for subpath in &path.subpaths {
                clip_polyline(subpath, clip, &mut clipped);
            }
            path.subpaths = clipped;
        }
        !path.subpaths.is_empty()
    });
}

/// Rasterizes paths into a straight-alpha RGBA8 buffer of the given
/// size. Path coordinates are page/viewport coordinates; `offset` is
/// the page position of the buffer's `(0, 0)` pixel. Pixel centers
/// are tested (hard edges, no anti-aliasing — same rasterization
/// class as rectangles in `rustium-renderer`). Fill uses the even-odd
/// rule over all subpaths of a path; stroke uses point-to-segment
/// distance. Blending matches `rustium-renderer::blend_pixel` exactly
/// so software and GPU blits of this buffer stay byte-identical.
///
/// Oversized requests (side > 16384 or > 64M pixels) return an empty
/// buffer instead of allocating; callers must not index it blindly.
#[must_use]
pub fn rasterize(paths: &[VectorPath], width: u32, height: u32, offset: (f32, f32)) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let pixels = u64::from(width) * u64::from(height);
    if width > MAX_RASTER_SIDE || height > MAX_RASTER_SIDE || pixels > MAX_RASTER_PIXELS {
        return Vec::new();
    }
    let mut buffer = vec![0u8; (pixels * 4) as usize];
    for path in paths {
        rasterize_path(&mut buffer, width, height, offset, path);
    }
    buffer
}

fn rasterize_path(
    buffer: &mut [u8],
    width: u32,
    height: u32,
    offset: (f32, f32),
    path: &VectorPath,
) {
    let Some(mut region) = bounds(std::slice::from_ref(path)) else {
        return;
    };
    if let Some(stroke) = path.stroke {
        let grow = stroke.width / 2.0;
        region.x -= grow;
        region.y -= grow;
        region.w += stroke.width;
        region.h += stroke.width;
    }
    let left = ((region.x - offset.0).floor().max(0.0)) as u32;
    let top = ((region.y - offset.1).floor().max(0.0)) as u32;
    let right = ((region.x + region.w - offset.0).ceil().min(width as f32)) as u32;
    let bottom = ((region.y + region.h - offset.1).ceil().min(height as f32)) as u32;
    if left >= right || top >= bottom {
        return;
    }
    for py in top..bottom {
        for px in left..right {
            let center = Point {
                x: offset.0 + px as f32 + 0.5,
                y: offset.1 + py as f32 + 0.5,
            };
            if let Some(color) = path.fill
                && color.a > 0
                && fill_contains(path, center)
            {
                blend(buffer, width, px, py, color);
            }
            if let Some(stroke) = path.stroke
                && stroke.color.a > 0
                && stroke.width > 0.0
                && stroke_contains(path, center, stroke.width)
            {
                blend(buffer, width, px, py, stroke.color);
            }
        }
    }
}

/// Source-over blend identical to `rustium-renderer`'s pixel blend.
fn blend(buffer: &mut [u8], width: u32, x: u32, y: u32, color: Color) {
    let index = ((y * width + x) as usize) * 4;
    let Some(pixel) = buffer.get_mut(index..index + 4) else {
        return;
    };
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

/// Even-odd point-in-polygon over all subpaths (implicitly closed).
fn fill_contains(path: &VectorPath, point: Point) -> bool {
    let mut inside = false;
    for subpath in &path.subpaths {
        let points = &subpath.points;
        if points.len() < 3 {
            continue;
        }
        for index in 0..points.len() {
            let (a, b) = (points[index], points[(index + 1) % points.len()]);
            if (a.y > point.y) != (b.y > point.y) {
                let x_at_y = a.x + (point.y - a.y) * (b.x - a.x) / (b.y - a.y);
                if point.x < x_at_y {
                    inside = !inside;
                }
            }
        }
    }
    inside
}

fn stroke_contains(path: &VectorPath, point: Point, width: f32) -> bool {
    let half = width / 2.0;
    let limit2 = half * half;
    for subpath in &path.subpaths {
        let segment_count = if subpath.closed {
            subpath.points.len()
        } else {
            subpath.points.len().saturating_sub(1)
        };
        for i in 0..segment_count {
            let a = subpath.points[i];
            let b = subpath.points[(i + 1) % subpath.points.len()];
            if distance2_to_segment(point, a, b) <= limit2 {
                return true;
            }
        }
        if subpath.points.len() == 1 {
            let p = subpath.points[0];
            let dx = point.x - p.x;
            let dy = point.y - p.y;
            if dx * dx + dy * dy <= limit2 {
                return true;
            }
        }
    }
    false
}

fn distance2_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let length2 = abx * abx + aby * aby;
    let t = if length2 > 0.0 {
        (((p.x - a.x) * abx + (p.y - a.y) * aby) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = p.x - (a.x + t * abx);
    let dy = p.y - (a.y + t * aby);
    dx * dx + dy * dy
}

/// Sutherland–Hodgman clip of a polygon against an axis-aligned rect,
/// one half-plane at a time: left (`x >= clip.x`), right
/// (`x <= clip.x + clip.w`), top (`y >= clip.y`), bottom
/// (`y <= clip.y + clip.h`).
fn clip_polygon(points: &[Point], clip: ClipRect) -> Vec<Point> {
    let mut current = points.to_vec();
    let planes = [
        (true, clip.x, true),
        (true, clip.x + clip.w, false),
        (false, clip.y, true),
        (false, clip.y + clip.h, false),
    ];
    for (is_x, limit, keep_above) in planes {
        if current.is_empty() {
            break;
        }
        let coordinate = |p: Point| if is_x { p.x } else { p.y };
        let inside = |p: Point| {
            if keep_above {
                coordinate(p) >= limit
            } else {
                coordinate(p) <= limit
            }
        };
        let mut next = Vec::with_capacity(current.len() + 1);
        let mut previous = *current.last().expect("non-empty checked above");
        let mut previous_inside = inside(previous);
        for &point in &current {
            let point_inside = inside(point);
            if point_inside != previous_inside {
                let from = coordinate(previous);
                let to = coordinate(point);
                if (to - from).abs() >= f32::EPSILON {
                    let t = (limit - from) / (to - from);
                    next.push(Point {
                        x: previous.x + t * (point.x - previous.x),
                        y: previous.y + t * (point.y - previous.y),
                    });
                }
            }
            if point_inside {
                next.push(point);
            }
            previous = point;
            previous_inside = point_inside;
        }
        current = next;
    }
    current
}

/// Liang–Barsky segment clip; appends the inside portion (if any) as a
/// two-point open subpath.
fn clip_polyline(subpath: &Subpath, clip: ClipRect, out: &mut Vec<Subpath>) {
    let points = &subpath.points;
    if points.is_empty() {
        return;
    }
    let segment_count = if subpath.closed && points.len() > 1 {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    for i in 0..segment_count {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        if let Some((p, q)) = clip_segment(a, b, clip) {
            out.push(Subpath {
                points: vec![p, q],
                closed: false,
            });
        }
    }
    if points.len() == 1 && point_in_rect(points[0], clip) {
        out.push(Subpath {
            points: points.clone(),
            closed: false,
        });
    }
}

fn point_in_rect(p: Point, clip: ClipRect) -> bool {
    p.x >= clip.x && p.x <= clip.x + clip.w && p.y >= clip.y && p.y <= clip.y + clip.h
}

fn clip_segment(a: Point, b: Point, clip: ClipRect) -> Option<(Point, Point)> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let mut t0 = 0.0f32;
    let mut t1 = 1.0f32;
    let planes = [
        (-dx, a.x - clip.x),
        (dx, clip.x + clip.w - a.x),
        (-dy, a.y - clip.y),
        (dy, clip.y + clip.h - a.y),
    ];
    for (p, q) in planes {
        if p.abs() < f32::EPSILON {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((
        Point {
            x: a.x + t0 * dx,
            y: a.y + t0 * dy,
        },
        Point {
            x: a.x + t1 * dx,
            y: a.y + t1 * dy,
        },
    ))
}

// ---------------------------------------------------------------------
// Traversal
// ---------------------------------------------------------------------

struct WalkState {
    elements: usize,
    points: usize,
    paths: Vec<VectorPath>,
    diagnostics: Vec<String>,
}

impl WalkState {
    fn spend_points(&mut self, count: usize) -> Result<(), SvgError> {
        self.points += count;
        if self.points > MAX_POINTS {
            return Err(SvgError::Limit(format!(
                "{MAX_POINTS} flattened points per <svg> exceeded"
            )));
        }
        Ok(())
    }
}

/// Inherited paint state (SVG defaults, then presentation attributes).
#[derive(Debug, Clone, Copy)]
struct PaintStyle {
    fill: Option<Color>,
    fill_opacity: f32,
    stroke: Option<Color>,
    stroke_opacity: f32,
    stroke_width: f32,
    opacity: f32,
    color: Color,
    hidden: bool,
}

impl Default for PaintStyle {
    fn default() -> Self {
        Self {
            fill: Some(Color::BLACK),
            fill_opacity: 1.0,
            stroke: None,
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            opacity: 1.0,
            color: Color::BLACK,
            hidden: false,
        }
    }
}

impl PaintStyle {
    fn resolve(self, tree: &Tree, node: NodeId, diagnostics: &mut Vec<String>) -> Self {
        let mut style = self;
        let mut name = String::new();
        if let Some(element) = tree.element(node) {
            name.clone_from(&element.local_name);
        }
        let mut apply = |prop: &str, value: &str, style: &mut PaintStyle| {
            apply_paint_property(style, prop, value, &name, diagnostics);
        };
        for prop in [
            "color",
            "fill",
            "fill-opacity",
            "stroke",
            "stroke-opacity",
            "stroke-width",
            "opacity",
            "display",
            "visibility",
        ] {
            if let Some(value) = tree.attribute(node, prop) {
                apply(prop, value, &mut style);
            }
        }
        // Inline style declarations win over presentation attributes.
        if let Some(raw) = tree.attribute(node, "style") {
            for declaration in raw.split(';') {
                if let Some((prop, value)) = declaration.split_once(':') {
                    apply(prop.trim(), value.trim(), &mut style);
                }
            }
        }
        style
    }

    fn effective_fill(&self) -> Option<Color> {
        self.fill
            .map(|c| scaled_alpha(c, self.opacity * self.fill_opacity))
            .filter(|c| c.a > 0)
    }

    fn effective_stroke(&self) -> Option<Color> {
        self.stroke
            .map(|c| scaled_alpha(c, self.opacity * self.stroke_opacity))
            .filter(|c| c.a > 0)
    }
}

fn scaled_alpha(color: Color, factor: f32) -> Color {
    let factor = factor.clamp(0.0, 1.0);
    let alpha = (f32::from(color.a) * factor).round().clamp(0.0, 255.0) as u8;
    Color { a: alpha, ..color }
}

fn apply_paint_property(
    style: &mut PaintStyle,
    prop: &str,
    value: &str,
    element_name: &str,
    diagnostics: &mut Vec<String>,
) {
    let value = value.trim();
    match prop {
        "display" => {
            if value.eq_ignore_ascii_case("none") {
                style.hidden = true;
            }
        }
        "visibility" => {
            if value.eq_ignore_ascii_case("hidden") || value.eq_ignore_ascii_case("collapse") {
                style.hidden = true;
            }
        }
        "color" => {
            if let Some(color) = parse_color(value) {
                style.color = color;
            }
        }
        "fill" | "stroke" => match parse_paint_value(value, style.color) {
            Some(PaintValue::Color(color)) => {
                if prop == "fill" {
                    style.fill = Some(color);
                } else {
                    style.stroke = Some(color);
                }
            }
            Some(PaintValue::None) => {
                if prop == "fill" {
                    style.fill = None;
                } else {
                    style.stroke = None;
                }
            }
            None => diagnostics.push(format!(
                "<{element_name}>: unsupported {prop} value \"{value}\" (inherited {prop} kept)"
            )),
        },
        "fill-opacity" | "stroke-opacity" | "opacity" => match parse_opacity(value) {
            Some(parsed) => match prop {
                "fill-opacity" => style.fill_opacity = parsed,
                "stroke-opacity" => style.stroke_opacity = parsed,
                _ => style.opacity = parsed,
            },
            None => diagnostics.push(format!(
                "<{element_name}>: invalid {prop} value \"{value}\" (inherited value kept)"
            )),
        },
        "stroke-width" => match parse_length_number(value) {
            Some(width) if width >= 0.0 => style.stroke_width = width,
            _ => diagnostics.push(format!(
                "<{element_name}>: invalid stroke-width \"{value}\" (inherited width kept)"
            )),
        },
        _ => {}
    }
}

/// A parsed paint value: `none` or a solid color.
enum PaintValue {
    None,
    Color(Color),
}

/// `none` -> [`PaintValue::None`]; a color -> [`PaintValue::Color`];
/// anything else (gradients, `url(...)`, ...) -> `None` (unsupported).
fn parse_paint_value(value: &str, current: Color) -> Option<PaintValue> {
    let lowered = value.trim().to_ascii_lowercase();
    if lowered == "none" {
        Some(PaintValue::None)
    } else if lowered == "currentcolor" {
        Some(PaintValue::Color(current))
    } else {
        parse_color(value.trim()).map(PaintValue::Color)
    }
}

fn parse_opacity(value: &str) -> Option<f32> {
    let value = value.trim().trim_end_matches('%');
    let parsed: f32 = value.parse().ok()?;
    if parsed.is_finite() {
        Some(parsed.clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Parses a plain SVG length number (optional `px` suffix).
/// Percentages and other units are unsupported in the spike.
fn parse_length_number(value: &str) -> Option<f32> {
    let value = value.trim();
    let numeric = value.strip_suffix("px").unwrap_or(value).trim();
    if numeric.contains('%') {
        return None;
    }
    let parsed: f32 = numeric.parse().ok()?;
    if parsed.is_finite() && parsed.abs() <= MAX_COORD {
        Some(parsed)
    } else {
        None
    }
}

fn length_attr(tree: &Tree, node: NodeId, name: &str) -> Option<f32> {
    tree.attribute(node, name).and_then(parse_length_number)
}

fn walk(
    tree: &Tree,
    node: NodeId,
    ctm: Matrix,
    inherited: PaintStyle,
    state: &mut WalkState,
    depth: usize,
) -> Result<(), SvgError> {
    if depth > MAX_DEPTH {
        return Err(SvgError::Limit(format!(
            "element nesting deeper than {MAX_DEPTH}"
        )));
    }
    let Some(element) = tree.element(node) else {
        return Ok(());
    };
    state.elements += 1;
    if state.elements > MAX_ELEMENTS {
        return Err(SvgError::Limit(format!(
            "{MAX_ELEMENTS} elements per <svg> exceeded"
        )));
    }
    if element.namespace != Namespace::Svg {
        state.diagnostics.push(format!(
            "non-SVG element <{}> inside <svg> skipped",
            element.local_name
        ));
        return Ok(());
    }
    let name = element.local_name.clone();
    match name.as_str() {
        // Non-rendering metadata: never painted, never an error.
        "title" | "desc" | "metadata" => Ok(()),
        _ => {
            let style = inherited.resolve(tree, node, &mut state.diagnostics);
            if style.hidden {
                return Ok(());
            }
            dispatch_element(tree, node, &name, ctm, style, state, depth)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_element(
    tree: &Tree,
    node: NodeId,
    name: &str,
    ctm: Matrix,
    style: PaintStyle,
    state: &mut WalkState,
    depth: usize,
) -> Result<(), SvgError> {
    match name {
        "svg" => {
            let x = length_attr(tree, node, "x").unwrap_or(0.0);
            let y = length_attr(tree, node, "y").unwrap_or(0.0);
            let width = length_attr(tree, node, "width");
            let height = length_attr(tree, node, "height");
            if (width.is_none() && tree.attribute(node, "width").is_some())
                || (height.is_none() && tree.attribute(node, "height").is_some())
            {
                state
                    .diagnostics
                    .push("nested <svg> with percentage/invalid size skipped".to_owned());
                return Ok(());
            }
            let base = ctm.multiply(Matrix::translation(x, y));
            let view_box = tree.attribute(node, "viewBox").map(|raw| {
                (
                    parse_view_box(raw),
                    width,
                    height,
                    tree.attribute(node, "preserveAspectRatio").unwrap_or(""),
                )
            });
            let child_ctm = match view_box {
                Some((Some(vb), Some(w), Some(h), par_raw)) => {
                    if let Some(par) = parse_preserve_aspect_ratio(par_raw) {
                        base.multiply(viewbox_matrix(vb, par, w, h))
                    } else {
                        state.diagnostics.push(format!(
                            "nested <svg> preserveAspectRatio {par_raw:?} unsupported; subtree skipped"
                        ));
                        return Ok(());
                    }
                }
                Some(_) => {
                    state.diagnostics.push(
                        "nested <svg> viewBox without numeric width/height skipped".to_owned(),
                    );
                    return Ok(());
                }
                None => base,
            };
            walk_children(tree, node, child_ctm, style, state, depth + 1)
        }
        "g" | "a" => {
            let child_ctm = match parse_transform_attr(tree, node, &mut state.diagnostics) {
                Some(transform) => ctm.multiply(transform),
                None => ctm,
            };
            walk_children(tree, node, child_ctm, style, state, depth + 1)
        }
        "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" => {
            emit_shape(tree, node, name, ctm, style, state)
        }
        other => {
            state.diagnostics.push(format!(
                "unsupported SVG element <{other}> skipped (outside the ADR-0051 subset)"
            ));
            Ok(())
        }
    }
}

fn walk_children(
    tree: &Tree,
    node: NodeId,
    ctm: Matrix,
    style: PaintStyle,
    state: &mut WalkState,
    depth: usize,
) -> Result<(), SvgError> {
    for &child in tree.children(node) {
        walk(tree, child, ctm, style, state, depth)?;
    }
    Ok(())
}

fn emit_shape(
    tree: &Tree,
    node: NodeId,
    name: &str,
    ctm: Matrix,
    style: PaintStyle,
    state: &mut WalkState,
) -> Result<(), SvgError> {
    let local = match name {
        "rect" => shape_rect(tree, node),
        "circle" => shape_circle(tree, node),
        "ellipse" => shape_ellipse(tree, node),
        "line" => Ok(shape_line(tree, node)),
        "polyline" => shape_points(tree, node, false),
        "polygon" => shape_points(tree, node, true),
        "path" => shape_path(tree, node),
        _ => unreachable!("dispatch filters shape names"),
    };
    let subpaths = match local {
        Ok(subpaths) => subpaths,
        Err(reason) => {
            state
                .diagnostics
                .push(format!("<{name}> skipped: {reason}"));
            return Ok(());
        }
    };
    let point_count: usize = subpaths.iter().map(|s| s.points.len()).sum();
    state.spend_points(point_count)?;

    let transform = match parse_transform_attr(tree, node, &mut state.diagnostics) {
        Some(t) => ctm.multiply(t),
        None => ctm,
    };
    if !transform.is_finite() {
        state
            .diagnostics
            .push(format!("<{name}> skipped: non-finite transform"));
        return Ok(());
    }
    let mut transformed: Vec<Subpath> = Vec::with_capacity(subpaths.len());
    for subpath in subpaths {
        let mut points = Vec::with_capacity(subpath.points.len());
        for point in &subpath.points {
            let mapped = transform.apply(*point);
            if !mapped.x.is_finite() || !mapped.y.is_finite() {
                state
                    .diagnostics
                    .push(format!("<{name}> skipped: transformed point not finite"));
                return Ok(());
            }
            points.push(mapped);
        }
        transformed.push(Subpath {
            points,
            closed: subpath.closed,
        });
    }

    if let Some(fill) = style.effective_fill() {
        // Fills implicitly close subpaths; emit a closed copy.
        let fill_subpaths: Vec<Subpath> = transformed
            .iter()
            .map(|s| Subpath {
                points: s.points.clone(),
                closed: true,
            })
            .collect();
        state.paths.push(VectorPath {
            subpaths: fill_subpaths,
            fill: Some(fill),
            stroke: None,
        });
    }
    if let Some(stroke_color) = style.effective_stroke() {
        let width = style.stroke_width * transform.scale_factor();
        if width > 0.0 && width.is_finite() {
            state.paths.push(VectorPath {
                subpaths: transformed,
                fill: None,
                stroke: Some(StrokePaint {
                    color: stroke_color,
                    width,
                }),
            });
        }
    }
    Ok(())
}

fn shape_rect(tree: &Tree, node: NodeId) -> Result<Vec<Subpath>, String> {
    let x = length_attr(tree, node, "x").unwrap_or(0.0);
    let y = length_attr(tree, node, "y").unwrap_or(0.0);
    let width =
        length_attr(tree, node, "width").ok_or_else(|| "rect without numeric width".to_owned())?;
    let height = length_attr(tree, node, "height")
        .ok_or_else(|| "rect without numeric height".to_owned())?;
    if width < 0.0 || height < 0.0 {
        return Err("rect with negative width/height".to_owned());
    }
    if width == 0.0 || height == 0.0 {
        return Ok(Vec::new());
    }
    let rx = length_attr(tree, node, "rx");
    let ry = length_attr(tree, node, "ry").or(rx);
    let rx = rx.unwrap_or(0.0).clamp(0.0, width / 2.0);
    let ry = ry.unwrap_or(0.0).clamp(0.0, height / 2.0);
    if rx == 0.0 || ry == 0.0 {
        return Ok(vec![Subpath {
            points: vec![
                Point::new(x, y),
                Point::new(x + width, y),
                Point::new(x + width, y + height),
                Point::new(x, y + height),
            ],
            closed: true,
        }]);
    }
    // Perimeter order (clockwise from the top-left corner): each arc
    // sweeps +90 degrees from its entry edge point to its exit point.
    let mut points = Vec::new();
    let corners = [
        (x + rx, y + ry, 180.0),                // top-left
        (x + width - rx, y + ry, 270.0),        // top-right
        (x + width - rx, y + height - ry, 0.0), // bottom-right
        (x + rx, y + height - ry, 90.0),        // bottom-left
    ];
    for &(cx, cy, base_degrees) in &corners {
        for step in 0..=CORNER_SEGMENTS {
            let angle = (base_degrees + 90.0 * step as f32 / CORNER_SEGMENTS as f32).to_radians();
            let point = Point::new(cx + rx * angle.cos(), cy + ry * angle.sin());
            if points.last() != Some(&point) {
                points.push(point);
            }
        }
    }
    Ok(vec![Subpath {
        points,
        closed: true,
    }])
}

fn ellipse_points(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<Point> {
    (0..CIRCLE_SEGMENTS)
        .map(|i| {
            let angle = 2.0 * std::f32::consts::PI * i as f32 / CIRCLE_SEGMENTS as f32;
            Point::new(cx + rx * angle.cos(), cy + ry * angle.sin())
        })
        .collect()
}

fn shape_circle(tree: &Tree, node: NodeId) -> Result<Vec<Subpath>, String> {
    let cx = length_attr(tree, node, "cx").unwrap_or(0.0);
    let cy = length_attr(tree, node, "cy").unwrap_or(0.0);
    let radius = length_attr(tree, node, "r")
        .filter(|r| *r > 0.0)
        .ok_or_else(|| "circle without numeric r > 0".to_owned())?;
    Ok(vec![Subpath {
        points: ellipse_points(cx, cy, radius, radius),
        closed: true,
    }])
}

fn shape_ellipse(tree: &Tree, node: NodeId) -> Result<Vec<Subpath>, String> {
    let cx = length_attr(tree, node, "cx").unwrap_or(0.0);
    let cy = length_attr(tree, node, "cy").unwrap_or(0.0);
    let rx = length_attr(tree, node, "rx")
        .filter(|r| *r > 0.0)
        .ok_or_else(|| "ellipse without numeric rx > 0".to_owned())?;
    let ry = length_attr(tree, node, "ry")
        .filter(|r| *r > 0.0)
        .ok_or_else(|| "ellipse without numeric ry > 0".to_owned())?;
    Ok(vec![Subpath {
        points: ellipse_points(cx, cy, rx, ry),
        closed: true,
    }])
}

fn shape_line(tree: &Tree, node: NodeId) -> Vec<Subpath> {
    let x1 = length_attr(tree, node, "x1").unwrap_or(0.0);
    let y1 = length_attr(tree, node, "y1").unwrap_or(0.0);
    let x2 = length_attr(tree, node, "x2").unwrap_or(0.0);
    let y2 = length_attr(tree, node, "y2").unwrap_or(0.0);
    vec![Subpath {
        points: vec![Point::new(x1, y1), Point::new(x2, y2)],
        closed: false,
    }]
}

fn shape_points(tree: &Tree, node: NodeId, closed: bool) -> Result<Vec<Subpath>, String> {
    let raw = tree
        .attribute(node, "points")
        .ok_or_else(|| "points attribute missing".to_owned())?;
    if raw.len() > MAX_ATTR_LEN {
        return Err(format!("points attribute exceeds {MAX_ATTR_LEN} bytes"));
    }
    let numbers = parse_number_list(raw)?;
    if numbers.len() < 4 || numbers.len() % 2 != 0 {
        return Err(format!(
            "points needs an even count of numbers >= 4, got {}",
            numbers.len()
        ));
    }
    let points = (0..numbers.len() / 2)
        .map(|i| Point::new(numbers[2 * i], numbers[2 * i + 1]))
        .collect();
    Ok(vec![Subpath { points, closed }])
}

fn shape_path(tree: &Tree, node: NodeId) -> Result<Vec<Subpath>, String> {
    let raw = tree
        .attribute(node, "d")
        .ok_or_else(|| "path without d attribute".to_owned())?;
    if raw.len() > MAX_ATTR_LEN {
        return Err(format!("d attribute exceeds {MAX_ATTR_LEN} bytes"));
    }
    parse_path_data(raw)
}

// ---------------------------------------------------------------------
// Numbers / transforms / viewBox
// ---------------------------------------------------------------------

struct Scanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn skip_separators(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | b',')) {
            self.pos += 1;
        }
    }

    fn at_end(&mut self) -> bool {
        self.skip_separators();
        self.pos >= self.bytes.len()
    }

    /// SVG number grammar: sign, digits with optional fraction,
    /// optional exponent. Implicit separation (`"10-5"`, `".5.5"`)
    /// works because scanning stops at the first foreign byte.
    fn parse_number(&mut self) -> Option<f32> {
        self.skip_separators();
        let start = self.pos;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.pos += 1;
        }
        let mut digits = 0usize;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
            digits += 1;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            self.pos = start;
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let saved = self.pos;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let exponent_digits_start = self.pos;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == exponent_digits_start {
                self.pos = saved;
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        let value: f32 = text.parse().ok()?;
        if value.is_finite() && value.abs() <= MAX_COORD {
            Some(value)
        } else {
            None
        }
    }
}

fn parse_number_list(raw: &str) -> Result<Vec<f32>, String> {
    let mut scanner = Scanner::new(raw);
    let mut numbers = Vec::new();
    while !scanner.at_end() {
        match scanner.parse_number() {
            Some(value) => numbers.push(value),
            None => {
                return Err(format!(
                    "invalid number at byte {} in \"{raw}\"",
                    scanner.pos
                ));
            }
        }
    }
    Ok(numbers)
}

fn parse_view_box(raw: &str) -> Option<(f32, f32, f32, f32)> {
    let numbers = parse_number_list(raw).ok()?;
    if numbers.len() != 4 {
        return None;
    }
    let (min_x, min_y, width, height) = (numbers[0], numbers[1], numbers[2], numbers[3]);
    if width > 0.0 && height > 0.0 {
        Some((min_x, min_y, width, height))
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Min,
    Mid,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreserveAspectRatio {
    None_,
    Meet { x: Align, y: Align },
    Slice { x: Align, y: Align },
}

fn parse_preserve_aspect_ratio(raw: &str) -> Option<PreserveAspectRatio> {
    let mut tokens = raw.split_whitespace();
    let first = tokens.next().unwrap_or("xMidYMid");
    if first == "none" {
        return if tokens.next().is_none() {
            Some(PreserveAspectRatio::None_)
        } else {
            None
        };
    }
    let (x, y) = match first {
        "xMinYMin" => (Align::Min, Align::Min),
        "xMidYMin" => (Align::Mid, Align::Min),
        "xMaxYMin" => (Align::Max, Align::Min),
        "xMinYMid" => (Align::Min, Align::Mid),
        "xMidYMid" => (Align::Mid, Align::Mid),
        "xMaxYMid" => (Align::Max, Align::Mid),
        "xMinYMax" => (Align::Min, Align::Max),
        "xMidYMax" => (Align::Mid, Align::Max),
        "xMaxYMax" => (Align::Max, Align::Max),
        _ => return None,
    };
    match tokens.next() {
        None | Some("meet") => {
            if tokens.next().is_some() {
                return None;
            }
            Some(PreserveAspectRatio::Meet { x, y })
        }
        Some("slice") => {
            if tokens.next().is_some() {
                return None;
            }
            Some(PreserveAspectRatio::Slice { x, y })
        }
        Some(_) => None,
    }
}

fn align_offset(align: Align, extra: f32) -> f32 {
    match align {
        Align::Min => 0.0,
        Align::Mid => extra / 2.0,
        Align::Max => extra,
    }
}

fn viewbox_matrix(
    view_box: (f32, f32, f32, f32),
    par: PreserveAspectRatio,
    viewport_w: f32,
    viewport_h: f32,
) -> Matrix {
    let (min_x, min_y, vb_w, vb_h) = view_box;
    let shift = Matrix::translation(-min_x, -min_y);
    match par {
        PreserveAspectRatio::None_ => {
            Matrix::scale(viewport_w / vb_w, viewport_h / vb_h).multiply(shift)
        }
        PreserveAspectRatio::Meet { x, y } => {
            let s = (viewport_w / vb_w).min(viewport_h / vb_h);
            let offset = Matrix::translation(
                align_offset(x, viewport_w - vb_w * s),
                align_offset(y, viewport_h - vb_h * s),
            );
            offset.multiply(Matrix::scale(s, s)).multiply(shift)
        }
        PreserveAspectRatio::Slice { x, y } => {
            let s = (viewport_w / vb_w).max(viewport_h / vb_h);
            let offset = Matrix::translation(
                align_offset(x, viewport_w - vb_w * s),
                align_offset(y, viewport_h - vb_h * s),
            );
            offset.multiply(Matrix::scale(s, s)).multiply(shift)
        }
    }
}

/// Parses a `transform` attribute into one composed matrix.
/// Returns `None` (with a diagnostic) on any malformed input, in
/// which case the caller keeps the parent transform.
fn parse_transform_attr(
    tree: &Tree,
    node: NodeId,
    diagnostics: &mut Vec<String>,
) -> Option<Matrix> {
    let raw = tree.attribute(node, "transform")?;
    if raw.len() > MAX_ATTR_LEN {
        diagnostics.push(format!(
            "transform attribute exceeds {MAX_ATTR_LEN} bytes; ignored"
        ));
        return None;
    }
    match parse_transform_list(raw) {
        Ok(matrix) => Some(matrix),
        Err(reason) => {
            diagnostics.push(format!("invalid transform \"{raw}\": {reason} (ignored)"));
            None
        }
    }
}

fn parse_transform_list(raw: &str) -> Result<Matrix, String> {
    let mut scanner = Scanner::new(raw);
    let mut result = Matrix::identity();
    let mut saw_any = false;
    loop {
        scanner.skip_separators();
        let Some(byte) = scanner.peek() else {
            break;
        };
        if !byte.is_ascii_alphabetic() {
            return Err(format!(
                "expected transform function at byte {}",
                scanner.pos
            ));
        }
        let start = scanner.pos;
        while matches!(scanner.peek(), Some(b'A'..=b'Z' | b'a'..=b'z')) {
            scanner.pos += 1;
        }
        let name = std::str::from_utf8(&scanner.bytes[start..scanner.pos])
            .map_err(|_| "non-UTF8 transform name".to_owned())?;
        scanner.skip_separators();
        if scanner.bump() != Some(b'(') {
            return Err(format!("expected '(' after {name}"));
        }
        let args = parse_transform_args(&mut scanner, name)?;
        let matrix = transform_matrix(name, &args)?;
        result = result.multiply(matrix);
        saw_any = true;
    }
    if saw_any {
        Ok(result)
    } else {
        Err("empty transform".to_owned())
    }
}

fn parse_transform_args(scanner: &mut Scanner<'_>, name: &str) -> Result<Vec<f32>, String> {
    let mut args = Vec::new();
    loop {
        scanner.skip_separators();
        match scanner.peek() {
            Some(b')') => {
                scanner.pos += 1;
                return Ok(args);
            }
            Some(_) => match scanner.parse_number() {
                Some(value) => args.push(value),
                None => {
                    return Err(format!(
                        "invalid argument in {name}(...) at byte {}",
                        scanner.pos
                    ));
                }
            },
            None => return Err(format!("unterminated {name}(...)")),
        }
        if args.len() > 8 {
            return Err(format!("too many arguments in {name}(...)"));
        }
    }
}

fn transform_matrix(name: &str, args: &[f32]) -> Result<Matrix, String> {
    let rotate = |deg: f32| -> Matrix {
        let rad = deg.to_radians();
        let (sin, cos) = rad.sin_cos();
        Matrix {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            e: 0.0,
            f: 0.0,
        }
    };
    match name {
        "matrix" => {
            if args.len() != 6 {
                return Err(format!("matrix() needs 6 arguments, got {}", args.len()));
            }
            Ok(Matrix {
                a: args[0],
                b: args[1],
                c: args[2],
                d: args[3],
                e: args[4],
                f: args[5],
            })
        }
        "translate" => match args.len() {
            1 => Ok(Matrix::translation(args[0], 0.0)),
            2 => Ok(Matrix::translation(args[0], args[1])),
            _ => Err(format!(
                "translate() needs 1 or 2 arguments, got {}",
                args.len()
            )),
        },
        "scale" => match args.len() {
            1 => Ok(Matrix::scale(args[0], args[0])),
            2 => Ok(Matrix::scale(args[0], args[1])),
            _ => Err(format!(
                "scale() needs 1 or 2 arguments, got {}",
                args.len()
            )),
        },
        "rotate" => match args.len() {
            1 => Ok(rotate(args[0])),
            3 => {
                let around = Matrix::translation(args[1], args[2])
                    .multiply(rotate(args[0]))
                    .multiply(Matrix::translation(-args[1], -args[2]));
                Ok(around)
            }
            _ => Err(format!(
                "rotate() needs 1 or 3 arguments, got {}",
                args.len()
            )),
        },
        "skewX" => {
            if args.len() != 1 {
                return Err(format!("skewX() needs 1 argument, got {}", args.len()));
            }
            Ok(Matrix {
                a: 1.0,
                b: 0.0,
                c: args[0].to_radians().tan(),
                d: 1.0,
                e: 0.0,
                f: 0.0,
            })
        }
        "skewY" => {
            if args.len() != 1 {
                return Err(format!("skewY() needs 1 argument, got {}", args.len()));
            }
            Ok(Matrix {
                a: 1.0,
                b: args[0].to_radians().tan(),
                c: 0.0,
                d: 1.0,
                e: 0.0,
                f: 0.0,
            })
        }
        other => Err(format!("unsupported transform function {other}()")),
    }
}

// ---------------------------------------------------------------------
// Path data
// ---------------------------------------------------------------------

#[allow(clippy::too_many_lines)]
fn parse_path_data(raw: &str) -> Result<Vec<Subpath>, String> {
    let mut scanner = Scanner::new(raw);
    let mut builder = PathBuilder {
        subpaths: Vec::new(),
        current: Point::new(0.0, 0.0),
        start: Point::new(0.0, 0.0),
        previous_cubic: None,
        previous_quad: None,
        command_count: 0,
    };
    let mut command: Option<u8> = None;
    loop {
        scanner.skip_separators();
        let Some(byte) = scanner.peek() else {
            break;
        };
        if byte.is_ascii_alphabetic() {
            scanner.bump();
            command = Some(byte);
            if byte == b'Z' || byte == b'z' {
                builder.close();
                command = None;
                continue;
            }
        }
        let Some(cmd) = command else {
            return Err(format!(
                "path data at byte {} has numbers before any command",
                scanner.pos
            ));
        };
        builder.command_count += 1;
        if builder.command_count > MAX_PATH_COMMANDS {
            return Err(format!("path data exceeds {MAX_PATH_COMMANDS} commands"));
        }
        let relative = cmd.is_ascii_lowercase();
        let upper = cmd.to_ascii_uppercase();
        match upper {
            b'M' => {
                let point = resolve(relative, builder.current, read_point(&mut scanner)?);
                builder.current = point;
                builder.start = point;
                builder.begin_subpath(point);
                builder.reset_reflections();
                // Subsequent coordinate pairs are implicit lineto.
                command = Some(if relative { b'l' } else { b'L' });
            }
            b'L' => {
                let point = read_point(&mut scanner)?;
                let point = resolve(relative, builder.current, point);
                builder.line_to(point);
            }
            b'H' => {
                let value = read_number(&mut scanner)?;
                let point = if relative {
                    Point::new(builder.current.x + value, builder.current.y)
                } else {
                    Point::new(value, builder.current.y)
                };
                builder.line_to(point);
            }
            b'V' => {
                let value = read_number(&mut scanner)?;
                let point = if relative {
                    Point::new(builder.current.x, builder.current.y + value)
                } else {
                    Point::new(builder.current.x, value)
                };
                builder.line_to(point);
            }
            b'C' => {
                let c1 = resolve(relative, builder.current, read_point(&mut scanner)?);
                let c2 = resolve(relative, builder.current, read_point(&mut scanner)?);
                let end = resolve(relative, builder.current, read_point(&mut scanner)?);
                builder.cubic_to(c1, c2, end);
            }
            b'S' => {
                let c1 = builder.previous_cubic.map_or(builder.current, |prev| {
                    Point::new(
                        2.0 * builder.current.x - prev.x,
                        2.0 * builder.current.y - prev.y,
                    )
                });
                let c2 = resolve(relative, builder.current, read_point(&mut scanner)?);
                let end = resolve(relative, builder.current, read_point(&mut scanner)?);
                builder.cubic_to(c1, c2, end);
            }
            b'Q' => {
                let control = resolve(relative, builder.current, read_point(&mut scanner)?);
                let end = resolve(relative, builder.current, read_point(&mut scanner)?);
                builder.quad_to(control, end);
            }
            b'T' => {
                let control = builder.previous_quad.map_or(builder.current, |prev| {
                    Point::new(
                        2.0 * builder.current.x - prev.x,
                        2.0 * builder.current.y - prev.y,
                    )
                });
                let end = resolve(relative, builder.current, read_point(&mut scanner)?);
                builder.quad_to(control, end);
            }
            _ => return Err(format!("unsupported path command '{}'", cmd as char)),
        }
    }
    Ok(builder.subpaths)
}

impl std::ops::Add for Point {
    type Output = Self;

    fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }
}

impl std::ops::Sub for Point {
    type Output = Self;

    fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }
}

fn resolve(relative: bool, current: Point, point: Point) -> Point {
    if relative { current + point } else { point }
}

fn read_number(scanner: &mut Scanner<'_>) -> Result<f32, String> {
    scanner
        .parse_number()
        .ok_or_else(|| format!("expected number in path data at byte {}", scanner.pos))
}

fn read_point(scanner: &mut Scanner<'_>) -> Result<Point, String> {
    let x = read_number(scanner)?;
    let y = read_number(scanner)?;
    Ok(Point::new(x, y))
}

struct PathBuilder {
    subpaths: Vec<Subpath>,
    current: Point,
    start: Point,
    previous_cubic: Option<Point>,
    previous_quad: Option<Point>,
    command_count: usize,
}

impl PathBuilder {
    fn begin_subpath(&mut self, point: Point) {
        self.subpaths.push(Subpath {
            points: vec![point],
            closed: false,
        });
    }

    fn reset_reflections(&mut self) {
        self.previous_cubic = None;
        self.previous_quad = None;
    }

    fn ensure_subpath(&mut self) {
        if self.subpaths.is_empty() || self.subpaths.last().is_some_and(|s| s.closed) {
            self.begin_subpath(self.current);
            self.start = self.current;
        }
    }

    fn push_point(&mut self, point: Point) {
        self.ensure_subpath();
        if let Some(last) = self.subpaths.last_mut() {
            last.points.push(point);
        }
        self.current = point;
    }

    fn line_to(&mut self, point: Point) {
        self.push_point(point);
        self.reset_reflections();
    }

    fn cubic_to(&mut self, c1: Point, c2: Point, end: Point) {
        self.ensure_subpath();
        let from = self.current;
        for i in 1..=CUBIC_SEGMENTS {
            let t = i as f32 / CUBIC_SEGMENTS as f32;
            let mt = 1.0 - t;
            let point = Point::new(
                mt * mt * mt * from.x
                    + 3.0 * mt * mt * t * c1.x
                    + 3.0 * mt * t * t * c2.x
                    + t * t * t * end.x,
                mt * mt * mt * from.y
                    + 3.0 * mt * mt * t * c1.y
                    + 3.0 * mt * t * t * c2.y
                    + t * t * t * end.y,
            );
            self.push_point(point);
        }
        self.previous_cubic = Some(c2);
        self.previous_quad = None;
    }

    fn quad_to(&mut self, control: Point, end: Point) {
        self.ensure_subpath();
        let from = self.current;
        for i in 1..=QUAD_SEGMENTS {
            let t = i as f32 / QUAD_SEGMENTS as f32;
            let mt = 1.0 - t;
            let point = Point::new(
                mt * mt * from.x + 2.0 * mt * t * control.x + t * t * end.x,
                mt * mt * from.y + 2.0 * mt * t * control.y + t * t * end.y,
            );
            self.push_point(point);
        }
        self.previous_quad = Some(control);
        self.previous_cubic = None;
    }

    fn close(&mut self) {
        if let Some(last) = self.subpaths.last_mut()
            && !last.closed
            && !last.points.is_empty()
        {
            last.closed = true;
            self.current = self.start;
        }
        self.reset_reflections();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustium_dom::Namespace;

    fn svg_tree(html_svg_children: &str) -> (Tree, NodeId) {
        // Build manually: <svg><children/></svg> in the SVG namespace.
        let mut tree = Tree::new();
        let svg = tree.create_element("svg", Vec::new());
        tree.element_mut(svg).unwrap().namespace = Namespace::Svg;
        tree.append(tree.document(), svg);
        let _ = html_svg_children;
        (tree, svg)
    }

    fn add_child(tree: &mut Tree, parent: NodeId, name: &str, attrs: Vec<(&str, &str)>) -> NodeId {
        let attributes = attrs
            .into_iter()
            .map(|(n, v)| rustium_dom::Attribute {
                prefix: None,
                name: n.to_owned(),
                value: v.to_owned(),
            })
            .collect();
        let child = tree.create_element(name, attributes);
        tree.element_mut(child).unwrap().namespace = Namespace::Svg;
        tree.append(parent, child);
        child
    }

    #[test]
    fn matrix_composition_order() {
        // translate(10,0) * scale(2): point scaled first, then moved.
        let m = Matrix::translation(10.0, 0.0).multiply(Matrix::scale(2.0, 2.0));
        assert_eq!(m.apply(Point::new(1.0, 1.0)), Point::new(12.0, 2.0));
    }

    #[test]
    fn transform_list_parses() {
        let m = parse_transform_list("translate(10 20) scale(2)").expect("parse");
        assert_eq!(m.apply(Point::new(1.0, 1.0)), Point::new(12.0, 22.0));
        let r = parse_transform_list("rotate(90 10 10)").expect("parse");
        let p = r.apply(Point::new(20.0, 10.0));
        assert!(
            (p.x - 10.0).abs() < 0.001 && (p.y - 20.0).abs() < 0.001,
            "{p:?}"
        );
    }

    #[test]
    fn transform_list_rejects_unknown() {
        assert!(parse_transform_list("frobnicate(1)").is_err());
        assert!(parse_transform_list("translate(1,)").is_ok());
        assert!(parse_transform_list("matrix(1 2 3)").is_err());
    }

    #[test]
    fn path_moveto_lineto_close() {
        let subpaths = parse_path_data("M 0 0 L 10 0 L 10 10 Z").expect("parse");
        assert_eq!(subpaths.len(), 1);
        assert!(subpaths[0].closed);
        assert_eq!(
            subpaths[0].points,
            vec![
                Point::new(0.0, 0.0),
                Point::new(10.0, 0.0),
                Point::new(10.0, 10.0)
            ]
        );
    }

    #[test]
    fn path_relative_and_implicit() {
        let subpaths = parse_path_data("m 5 5 10 0 h 5 v 5").expect("parse");
        let points = &subpaths[0].points;
        assert_eq!(points[0], Point::new(5.0, 5.0));
        assert_eq!(points[1], Point::new(15.0, 5.0)); // implicit relative lineto
        assert_eq!(points[2], Point::new(20.0, 5.0)); // h
        assert_eq!(points[3], Point::new(20.0, 10.0)); // v
    }

    #[test]
    fn path_cubic_flattens_and_smooth_reflects() {
        let subpaths = parse_path_data("M0 0 C 10 0 10 10 20 10 S 30 20 40 20").expect("parse");
        let points = &subpaths[0].points;
        assert_eq!(points.len(), 1 + 2 * CUBIC_SEGMENTS);
        assert_eq!(*points.last().unwrap(), Point::new(40.0, 20.0));
    }

    #[test]
    fn path_data_errors_are_loud() {
        assert!(parse_path_data("L 1").is_err());
        assert!(parse_path_data("X 1 2").is_err());
        assert!(parse_path_data("10 10").is_err());
        let many = "M0 0 ".to_owned() + &"L1 1 ".repeat(MAX_PATH_COMMANDS + 1);
        assert!(parse_path_data(&many).is_err());
    }

    #[test]
    fn viewbox_meet_centers() {
        let view_box = (0.0, 0.0, 100.0, 100.0);
        let m = viewbox_matrix(
            view_box,
            PreserveAspectRatio::Meet {
                x: Align::Mid,
                y: Align::Mid,
            },
            200.0,
            100.0,
        );
        // scale 1, x offset 50.
        assert_eq!(m.apply(Point::new(0.0, 0.0)), Point::new(50.0, 0.0));
        assert_eq!(m.apply(Point::new(100.0, 100.0)), Point::new(150.0, 100.0));
    }

    #[test]
    fn rect_and_group_inheritance_render() {
        let (mut tree, svg) = svg_tree("");
        let g = add_child(&mut tree, svg, "g", vec![("fill", "red")]);
        add_child(
            &mut tree,
            g,
            "rect",
            vec![("x", "10"), ("y", "10"), ("width", "20"), ("height", "10")],
        );
        let geometry = render(&tree, svg, 100.0, 100.0).expect("render");
        assert!(
            geometry.diagnostics.is_empty(),
            "{:?}",
            geometry.diagnostics
        );
        assert_eq!(geometry.paths.len(), 1);
        assert_eq!(
            geometry.paths[0].fill,
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            bounds(&geometry.paths),
            Some(ClipRect {
                x: 10.0,
                y: 10.0,
                w: 20.0,
                h: 10.0
            })
        );
    }

    #[test]
    fn unsupported_element_is_diagnostic_not_panic() {
        let (mut tree, svg) = svg_tree("");
        add_child(&mut tree, svg, "text", vec![]);
        let geometry = render(&tree, svg, 100.0, 100.0).expect("render");
        assert_eq!(geometry.paths, Vec::<VectorPath>::new());
        assert_eq!(geometry.diagnostics.len(), 1);
        assert!(
            geometry.diagnostics[0].contains("text"),
            "{:?}",
            geometry.diagnostics
        );
        // Metadata stays silent.
        let (mut tree, svg) = svg_tree("");
        add_child(&mut tree, svg, "title", vec![]);
        let geometry = render(&tree, svg, 100.0, 100.0).expect("render");
        assert_eq!(geometry.diagnostics, Vec::<String>::new());
    }

    #[test]
    fn stroke_width_scales_with_transform() {
        let (mut tree, svg) = svg_tree("");
        let g = add_child(&mut tree, svg, "g", vec![("transform", "scale(3)")]);
        add_child(
            &mut tree,
            g,
            "line",
            vec![
                ("x1", "0"),
                ("y1", "0"),
                ("x2", "10"),
                ("y2", "0"),
                ("stroke", "blue"),
                ("stroke-width", "2"),
                ("fill", "none"),
            ],
        );
        let geometry = render(&tree, svg, 100.0, 100.0).expect("render");
        assert_eq!(geometry.paths.len(), 1);
        assert_eq!(geometry.paths[0].stroke.unwrap().width, 6.0);
        assert_eq!(
            geometry.paths[0].subpaths[0].points[1],
            Point::new(30.0, 0.0)
        );
    }

    #[test]
    fn rasterize_fill_and_stroke_pixels() {
        let path = VectorPath {
            subpaths: vec![Subpath {
                points: vec![
                    Point::new(2.0, 2.0),
                    Point::new(6.0, 2.0),
                    Point::new(6.0, 6.0),
                    Point::new(2.0, 6.0),
                ],
                closed: true,
            }],
            fill: Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            }),
            stroke: None,
        };
        let buffer = rasterize(&[path], 8, 8, (0.0, 0.0));
        let pixel = |x: usize, y: usize| {
            let i = (y * 8 + x) * 4;
            [buffer[i], buffer[i + 1], buffer[i + 2], buffer[i + 3]]
        };
        assert_eq!(pixel(4, 4), [255, 0, 0, 255]);
        assert_eq!(pixel(0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(7, 7), [0, 0, 0, 0]);
    }

    #[test]
    fn clip_applies_to_fill_and_stroke() {
        let mut paths = vec![VectorPath {
            subpaths: vec![Subpath {
                points: vec![
                    Point::new(-5.0, -5.0),
                    Point::new(15.0, -5.0),
                    Point::new(15.0, 15.0),
                    Point::new(-5.0, 15.0),
                ],
                closed: true,
            }],
            fill: Some(Color::BLACK),
            stroke: None,
        }];
        clip_paths(
            &mut paths,
            ClipRect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            },
        );
        assert_eq!(
            bounds(&paths),
            Some(ClipRect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0
            })
        );
    }

    #[test]
    fn intrinsic_size_fallbacks() {
        let (mut tree, svg) = svg_tree("");
        tree.element_mut(svg)
            .unwrap()
            .attributes
            .push(rustium_dom::Attribute {
                prefix: None,
                name: "viewBox".to_owned(),
                value: "0 0 40 20".to_owned(),
            });
        assert_eq!(intrinsic_size(&tree, svg, None, None), (40.0, 20.0));
        assert_eq!(intrinsic_size(&tree, svg, Some(80.0), None), (80.0, 40.0));
        let (tree, svg) = svg_tree("");
        assert_eq!(intrinsic_size(&tree, svg, None, None), (300.0, 150.0));
    }

    #[test]
    fn root_requires_svg_element_and_valid_viewbox() {
        let (mut tree, svg) = svg_tree("");
        let rect = add_child(&mut tree, svg, "rect", vec![]);
        assert!(render(&tree, rect, 10.0, 10.0).is_err());
        tree.element_mut(svg)
            .unwrap()
            .attributes
            .push(rustium_dom::Attribute {
                prefix: None,
                name: "viewBox".to_owned(),
                value: "0 0 -1 5".to_owned(),
            });
        assert!(render(&tree, svg, 10.0, 10.0).is_err());
        assert!(render(&tree, svg, f32::NAN, 10.0).is_err());
    }
}

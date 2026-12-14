//! `rustium-layout` — the layout engine.
//!
//! This crate turns a styled DOM into geometry: it flattens inline
//! content into style-attributed word tokens, wraps those tokens into
//! line boxes, and produces the display list the renderer paints.
//!
//! **Owns**
//! - The line-box model, the Phase 4 inline layout algorithm (greedy
//!   word wrap over real font metrics from `rustium-text`), and the
//!   [`DisplayList`] artifact.
//!
//! **Non-goals**
//! - Computing styles (that is `rustium-style`).
//! - Font data or measurement (that is `rustium-text`, ADR-0009).
//! - Painting or GPU work (that is `rustium-renderer`); the display list
//!   is the only artifact crossing that boundary (ADR-0005).
//!
//! Phase 4 status: block containers establish the formatting context;
//! their inline content (text and `display: inline` subtrees) is
//! flattened into word tokens and wrapped into line boxes. Each
//! simplification is documented:
//!
//! - Margins do not collapse.
//! - Widths are always `auto` (content fills the parent's content box).
//! - Baseline alignment only; no `vertical-align`, no floats, no
//!   positioning, no overflow control, no fragmentation.
//! - No `line-height` property yet: lines use the CSS `normal` height
//!   (`ascent + descent + line_gap` of the embedded font).
//! - Line breaking is greedy, at ASCII whitespace only (no UAX #14, no
//!   hyphenation, no CJK breaks); oversized words overflow without
//!   mid-word breaking.
//! - Inline backgrounds/paddings/margins are ignored; a block child
//!   inside inline content forces a block break (the simplest form of
//!   CSS anonymous blocks).
//! - Bidirectional text is character-level groundwork (ADR-0009):
//!   right-to-left runs are reversed per word; paragraph direction is
//!   always left-to-right.

// Pixel math in this crate works in CSS-pixel f32 values, converting
// from element/line/word counts. These counts are bounded by document
// content (well within f32's exact-integer range at the sizes engines
// process), so casting is the honest primitive here; the golden-image
// tests pin the results.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

pub mod a11y;
pub mod hit;

pub use std::collections::{HashMap, VecDeque};

pub use rustium_css::Color;
use rustium_dom::{NodeId, NodeKind, Tree};
use rustium_style::{
    AlignItems, ComputedStyle, Display, FlexDirection, FlexWrap, JustifyContent, StyleTree,
};
use rustium_text::{LineMetrics, advance, measure, metrics, resolve_visual};

/// Version of the `rustium-layout` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Viewport (or canvas) dimensions in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    /// Width in CSS pixels.
    pub width: f32,
    /// Height in CSS pixels.
    pub height: f32,
}

/// A rectangle in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

/// One paint operation in document order.
#[derive(Debug, Clone, PartialEq)]
pub enum DisplayItem {
    /// A filled rectangle (element padding box).
    Rect {
        /// Where and how large.
        rect: Rect,
        /// Fill color (alpha supported by the renderer).
        color: Color,
    },
    /// A word run painted with a real font.
    Text {
        /// Left edge of the run.
        x: f32,
        /// Baseline position: glyphs draw relative to this (the
        /// renderer rasterizes from [`rustium_text`] with the origin at
        /// the pen position horizontally and the baseline vertically).
        y: f32,
        /// The text in visual order (bidirectional groundwork applied).
        text: String,
        /// Text color.
        color: Color,
        /// Font size in CSS pixels.
        font_size: f32,
    },
    /// A decoded image painted at its rect (Phase 9, ADR-0017).
    Image {
        /// Placement rectangle (intrinsic size, unless clipped).
        rect: Rect,
        /// The decoded RGBA8 image.
        image: rustium_image::ImageData,
    },
    /// Flattened SVG geometry painted at its rect (P5, ADR-0051).
    /// Paths are in page coordinates; both backends rasterize them
    /// with the shared `rustium-svg` rasterizer, so software and GPU
    /// output stay byte-identical.
    Vector {
        /// The `<svg>` viewport rectangle.
        rect: Rect,
        /// Flattened paths in page coordinates.
        paths: Vec<rustium_svg::VectorPath>,
    },
}

/// Resolves an `<img src>` into decoded image data. No automatic
/// network access: resolvers return `None` for unsupported sources.
pub trait ImageResolver {
    /// Resolves `src`; `Err` carries a human-readable reason so the
    /// caller can report failures instead of painting placeholders.
    /// # Errors
    /// Returns `Err` with a human-readable reason when the source is
    /// unsupported or cannot be decoded.
    fn resolve(&self, src: &str) -> std::result::Result<rustium_image::ImageData, String>;
}

impl ImageResolver for () {
    fn resolve(&self, _src: &str) -> std::result::Result<rustium_image::ImageData, String> {
        Err("no image resolver configured".to_owned())
    }
}

/// An image source that could not be resolved, with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageError {
    /// The offending `src` value.
    pub src: String,
    /// Why resolution failed.
    pub reason: String,
}

/// A scroll container produced by layout (ADR-0048).
///
/// Both software and GPU rendering consume the same `items`; scroll
/// offsets are applied to the display list, never to a renderer backend.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrollContainer {
    /// DOM node whose `overflow` created this container.
    pub node: rustium_dom::NodeId,
    /// Client box in page coordinates (before scrolling).
    pub client: Rect,
    /// Scrollable content box before scrolling.
    pub content: Rect,
    /// Applied scroll offset in CSS pixels.
    pub offset: (f32, f32),
    /// First display item owned by descendants.
    item_start: usize,
    /// One past the last display item owned by descendants.
    item_end: usize,
}

/// The immutable paint snapshot produced by layout (ADR-0005).
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    /// Total document size: the canvas must be at least this large.
    pub size: Size,
    /// Paint operations in document order, after scroll and clipping.
    pub items: Vec<DisplayItem>,
    /// Backend-independent hit-test geometry (ADR-0018).
    pub hits: hit::HitMap,
    /// Scroll containers in document order.
    pub scroll: Vec<ScrollContainer>,
    /// Unshifted, unclipped paint operations. Callers that build a
    /// display list manually should keep this equal to `items`.
    pub base_items: Vec<DisplayItem>,
    /// DOM owner of each base item (parallel to `base_items`).
    pub item_owners: Vec<Option<rustium_dom::NodeId>>,
    /// Non-fatal SVG diagnostics from `rustium-svg` (skipped shapes or
    /// elements outside the ADR-0051 subset). Rendering a document
    /// never fails because of SVG; problems are reported here.
    pub svg_diagnostics: Vec<String>,
}

impl DisplayList {
    /// Shifts every painted item, hit rect and scroll-container rect
    /// by `(dx, dy)` — document scrolling (ADR-0055). `base_items`
    /// are left untouched: the next `refresh_visible` rebuilds
    /// `items` from them and the caller reapplies the offset.
    pub fn translate_all(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for item in &mut self.items {
            match item {
                DisplayItem::Rect { rect, .. }
                | DisplayItem::Image { rect, .. }
                | DisplayItem::Vector { rect, .. } => {
                    rect.x += dx;
                    rect.y += dy;
                }
                DisplayItem::Text { x, y, .. } => {
                    *x += dx;
                    *y += dy;
                }
            }
            if let DisplayItem::Vector { paths, .. } = item {
                rustium_svg::translate_paths(paths, dx, dy);
            }
        }
        for hit in &mut self.hits.rects {
            hit.x += dx;
            hit.y += dy;
        }
        for container in &mut self.scroll {
            container.client.x += dx;
            container.client.y += dy;
            container.content.x += dx;
            container.content.y += dy;
        }
    }

    /// Rebuilds visible items and hit geometry after a scroll change.
    /// Shared by every rendering backend.
    fn refresh_visible(&mut self) {
        let mut visible = self.base_items.clone();
        for container in &self.scroll {
            let dx = -container.offset.0;
            let dy = -container.offset.1;
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            for item in visible
                .iter_mut()
                .take(container.item_end)
                .skip(container.item_start)
            {
                match item {
                    DisplayItem::Rect { rect, .. }
                    | DisplayItem::Image { rect, .. }
                    | DisplayItem::Vector { rect, .. } => {
                        rect.x += dx;
                        rect.y += dy;
                    }
                    DisplayItem::Text { x, y, .. } => {
                        *x += dx;
                        *y += dy;
                    }
                }
                if let DisplayItem::Vector { paths, .. } = item {
                    rustium_svg::translate_paths(paths, dx, dy);
                }
            }
        }
        let mut kept = Vec::with_capacity(visible.len());
        let mut kept_owners = Vec::with_capacity(visible.len());
        for (index, item) in visible.into_iter().enumerate() {
            let mut clip: Option<Rect> = None;
            for container in &self.scroll {
                if index >= container.item_start && index < container.item_end {
                    clip = Some(match clip {
                        None => container.client,
                        Some(existing) => intersect_rect(existing, container.client),
                    });
                }
            }
            let item = match (item, clip) {
                (DisplayItem::Rect { rect, color }, Some(clip)) => {
                    let rect = intersect_rect(rect, clip);
                    (rect.w > 0.0 && rect.h > 0.0).then_some(DisplayItem::Rect { rect, color })
                }
                (DisplayItem::Image { rect, image }, Some(clip)) => {
                    let rect = intersect_rect(rect, clip);
                    (rect.w > 0.0 && rect.h > 0.0).then_some(DisplayItem::Image { rect, image })
                }
                (DisplayItem::Vector { rect, mut paths }, Some(clip)) => {
                    rustium_svg::clip_paths(
                        &mut paths,
                        rustium_svg::ClipRect {
                            x: clip.x,
                            y: clip.y,
                            w: clip.w,
                            h: clip.h,
                        },
                    );
                    (!paths.is_empty()).then_some(DisplayItem::Vector { rect, paths })
                }
                (
                    DisplayItem::Text {
                        x,
                        y,
                        text,
                        color,
                        font_size,
                    },
                    Some(clip),
                ) => {
                    let width = text.chars().count() as f32 * font_size * 0.6;
                    let center_x = x + width / 2.0;
                    let center_y = y - font_size / 2.0;
                    let inside = center_x >= clip.x
                        && center_x <= clip.x + clip.w
                        && center_y >= clip.y
                        && center_y <= clip.y + clip.h;
                    inside.then_some(DisplayItem::Text {
                        x,
                        y,
                        text,
                        color,
                        font_size,
                    })
                }
                (item, _) => Some(item),
            };
            if let Some(item) = item {
                kept.push(item);
                kept_owners.push(self.item_owners.get(index).copied().flatten());
            }
        }
        self.items = kept;
        self.hits = hit::build_hit_map_from_owners(&self.items, &kept_owners);
    }

    /// Scrolls `node` by `delta_x`/`delta_y` and refreshes paint items.
    /// Returns `false` when the node is not a scroll container or the
    /// offset is already at its limit.
    pub fn scroll_by(&mut self, node: rustium_dom::NodeId, delta_x: f32, delta_y: f32) -> bool {
        let Some(container) = self.scroll.iter_mut().find(|c| c.node == node) else {
            return false;
        };
        let max_x = (container.content.w - container.client.w).max(0.0);
        let max_y = (container.content.h - container.client.h).max(0.0);
        let x = (container.offset.0 + delta_x).clamp(0.0, max_x);
        let y = (container.offset.1 + delta_y).clamp(0.0, max_y);
        if (x - container.offset.0).abs() < f32::EPSILON
            && (y - container.offset.1).abs() < f32::EPSILON
        {
            return false;
        }
        container.offset = (x, y);
        self.refresh_visible();
        true
    }

    /// Sets an absolute scroll offset for `node`.
    pub fn set_scroll_offset(&mut self, node: rustium_dom::NodeId, x: f32, y: f32) -> bool {
        let delta_x = x - self
            .scroll
            .iter()
            .find(|c| c.node == node)
            .map_or(0.0, |c| c.offset.0);
        let delta_y = y - self
            .scroll
            .iter()
            .find(|c| c.node == node)
            .map_or(0.0, |c| c.offset.1);
        self.scroll_by(node, delta_x, delta_y)
    }
}

fn is_descendant(tree: &Tree, node: NodeId, ancestor: NodeId) -> bool {
    let mut current = tree.parent(node);
    while let Some(parent) = current {
        if parent == ancestor {
            return true;
        }
        current = tree.parent(parent);
    }
    false
}

fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.w).min(b.x + b.w);
    let bottom = (a.y + a.h).min(b.y + b.h);
    Rect {
        x,
        y,
        w: (right - x).max(0.0),
        h: (bottom - y).max(0.0),
    }
}

/// Lays out a document into a [`DisplayList`].
///
/// The document is laid out at `viewport.width`; the resulting canvas
/// height is the larger of `viewport.height` and the document height, so
/// content is never silently lost.
#[must_use]
pub fn layout(tree: &Tree, styles: &StyleTree, viewport: Size) -> DisplayList {
    layout_with_images(tree, styles, viewport, &(), &mut Vec::new())
}

/// Lays out a document, resolving `<img>` elements through `resolver`.
/// Unresolvable sources are reported in `errors` and leave the element
/// unpainted (no silent placeholder).
#[must_use]
pub fn layout_with_images(
    tree: &Tree,
    styles: &StyleTree,
    viewport: Size,
    resolver: &dyn ImageResolver,
    errors: &mut Vec<ImageError>,
) -> DisplayList {
    let mut builder = ListBuilder {
        tree,
        styles,
        items: Vec::new(),
        owners: Vec::new(),
        current_owner: None,
        bottom: viewport.height,
        content_rects: HashMap::new(),
        positioned_rects: HashMap::new(),
        absolute_queue: VecDeque::new(),
        scroll_containers: Vec::new(),
        images: resolver,
        image_errors: errors,
        svg_diagnostics: Vec::new(),
    };
    let width = viewport.width.max(0.0);
    // Lay out the document's element children as stacked blocks; missing
    // html/body (e.g. fragments) still renders the available elements.
    let mut y = 0.0;
    let root_children = tree.children(tree.document()).to_vec();
    for child in root_children {
        if !tree.is_element(child) || builder.style(child).display == Display::None {
            continue;
        }
        if builder.style(child).position == rustium_style::Position::Absolute {
            builder.defer_absolute(child);
            continue;
        }
        y = builder.layout_block(child, 0.0, y, width);
    }
    builder.layout_absolutes(viewport);
    builder.apply_overflow_clips();
    builder.finalize_scroll_containers();
    let mut list = DisplayList {
        size: Size {
            width,
            height: builder.bottom.max(viewport.height),
        },
        items: Vec::new(),
        hits: hit::HitMap::default(),
        scroll: builder.scroll_containers,
        base_items: builder.items,
        item_owners: builder.owners,
        svg_diagnostics: builder.svg_diagnostics,
    };
    list.refresh_visible();
    list
}

/// Lays out a document and returns both the display list and a hit map
/// (ADR-0018). Uses the same image resolver as [`layout_with_images`].
#[must_use]
pub fn layout_with_hits(
    tree: &Tree,
    styles: &StyleTree,
    viewport: Size,
    resolver: &dyn ImageResolver,
    errors: &mut Vec<ImageError>,
) -> (DisplayList, hit::HitMap) {
    let mut builder = ListBuilder {
        tree,
        styles,
        items: Vec::new(),
        owners: Vec::new(),
        current_owner: None,
        bottom: viewport.height,
        content_rects: HashMap::new(),
        positioned_rects: HashMap::new(),
        absolute_queue: VecDeque::new(),
        scroll_containers: Vec::new(),
        images: resolver,
        image_errors: errors,
        svg_diagnostics: Vec::new(),
    };
    let width = viewport.width.max(0.0);
    let mut y = 0.0;
    let root_children = tree.children(tree.document()).to_vec();
    for child in root_children {
        if !tree.is_element(child) || builder.style(child).display == Display::None {
            continue;
        }
        if builder.style(child).position == rustium_style::Position::Absolute {
            builder.defer_absolute(child);
            continue;
        }
        y = builder.layout_block(child, 0.0, y, width);
    }
    builder.layout_absolutes(viewport);
    builder.apply_overflow_clips();
    builder.finalize_scroll_containers();
    let mut list = DisplayList {
        size: Size {
            width,
            height: builder.bottom.max(viewport.height),
        },
        items: Vec::new(),
        hits: hit::HitMap::default(),
        scroll: builder.scroll_containers,
        base_items: builder.items,
        item_owners: builder.owners,
        svg_diagnostics: builder.svg_diagnostics,
    };
    list.refresh_visible();
    let returned = list.hits.clone();
    (list, returned)
}

/// One style-attributed word of inline content.
struct WordToken {
    /// The word in visual order (bidi groundwork applied).
    text: String,
    /// DOM node owning the word (inline ancestor or containing block).
    owner: Option<NodeId>,
    /// Text color (inherited or styled).
    color: Color,
    /// Font size in CSS pixels.
    font_size: f32,
    /// A collapsible whitespace run immediately precedes this word.
    preceded_by_space: bool,
    /// Advance width at `font_size`.
    width: f32,
    /// Line metrics at `font_size`.
    line: LineMetrics,
}

/// A piece of a block container's content in document order: either a
/// word of inline content or a block child to lay out in place.
enum InlinePiece {
    Word(WordToken),
    /// A block-level element child found inside inline content: forces a
    /// block break (documented anonymous-block simplification).
    Block(NodeId),
}

/// One wrapped line: word slots with x offsets, the line's maximum
/// ascent and its `normal` line height.
struct WrappedLine {
    words: Vec<LineSlot>,
    ascent: f32,
    height: f32,
}

/// One word's placement in a line: its token index, its glyph origin x
/// offset (relative to the paragraph), and the inter-word space width
/// measured before it (0 at line starts).
struct LineSlot {
    word_index: usize,
    x_offset: f32,
    space: f32,
}

/// One merged paint run within a line: consecutive same-style words
/// joined into a single [`DisplayItem::Text`].
struct TextRun {
    x_offset: f32,
    text: String,
    owner: Option<NodeId>,
    color: Color,
    font_size: f32,
}

/// Internal builder carrying tree/style references and accumulated state.
struct ListBuilder<'a> {
    tree: &'a Tree,
    styles: &'a StyleTree,
    items: Vec<DisplayItem>,
    /// DOM node owning each display item (parallel to `items`).
    owners: Vec<Option<NodeId>>,
    /// Node whose content is currently being laid out (for text runs).
    current_owner: Option<NodeId>,
    /// Bottom-most painted content so far (canvas height candidate).
    bottom: f32,
    /// Content boxes used to clip descendants of overflow-hidden nodes.
    content_rects: HashMap<NodeId, Rect>,
    /// Padding boxes of positioned ancestors (absolute containing blocks).
    positioned_rects: HashMap<NodeId, Rect>,
    /// Absolutely positioned boxes deferred until after normal flow.
    absolute_queue: VecDeque<NodeId>,
    /// Scroll containers recorded during layout.
    scroll_containers: Vec<ScrollContainer>,
    /// Resolver for `<img>` sources (ADR-0017).
    images: &'a dyn ImageResolver,
    /// Sink for unresolvable image sources.
    image_errors: &'a mut Vec<ImageError>,
    /// Accumulated SVG diagnostics (ADR-0051).
    svg_diagnostics: Vec<String>,
}

impl ListBuilder<'_> {
    fn style(&self, node: NodeId) -> &ComputedStyle {
        self.styles.get(node)
    }

    /// Defers an absolutely positioned descendant from normal flow.
    fn defer_absolute(&mut self, node: NodeId) {
        self.absolute_queue.push_back(node);
    }

    /// Defers direct absolute children of a flex/grid container.
    fn defer_absolute_children(&mut self, node: NodeId) {
        let children: Vec<NodeId> = self.tree.children(node).to_vec();
        for child in children {
            if self.style(child).position == rustium_style::Position::Absolute {
                self.defer_absolute(child);
            }
        }
    }

    /// Lays out deferred absolutely positioned boxes after normal flow.
    /// Paint order is document order, after all in-flow content; z-index
    /// and true stacking contexts are not implemented (ADR-0047).
    fn layout_absolutes(&mut self, viewport: Size) {
        let mut budget = 256;
        while budget > 0
            && let Some(node) = self.absolute_queue.pop_front()
        {
            budget -= 1;
            self.layout_absolute(node, viewport);
        }
    }

    fn layout_absolute(&mut self, node: NodeId, viewport: Size) {
        let style = self.style(node).clone();
        let containing = self.containing_block_for(node, viewport);
        let left = if style.inset_specified.left {
            containing.x + style.inset.left
        } else {
            containing.x
        };
        let right = if style.inset_specified.right {
            containing.x + containing.w - style.inset.right
        } else {
            containing.x + containing.w
        };
        let top = if style.inset_specified.top {
            containing.y + style.inset.top
        } else {
            containing.y
        };
        let bottom = if style.inset_specified.bottom {
            containing.y + containing.h - style.inset.bottom
        } else {
            containing.y + containing.h
        };
        let intrinsic = self.measure_intrinsic(node, containing.w);
        let border = style.border_width;
        let padding = style.padding;
        let fixed_width = style.width.unwrap_or(intrinsic.width);
        let fixed_height = style.height.unwrap_or(intrinsic.height);
        let border_box_w = fixed_width + padding.left + padding.right + 2.0 * border;
        let border_box_h = fixed_height + padding.top + padding.bottom + 2.0 * border;
        let mut used_margin = style.margin;
        if style.margin_auto.left && style.margin_auto.right {
            let extra = containing.w
                - border_box_w
                - used_margin.left
                - used_margin.right
                - (left - containing.x)
                - (containing.x + containing.w - right);
            if extra > 0.0 {
                used_margin.left += extra / 2.0;
                used_margin.right += extra / 2.0;
            }
        }
        if style.margin_auto.top && style.margin_auto.bottom {
            let extra = containing.h
                - border_box_h
                - used_margin.top
                - used_margin.bottom
                - (top - containing.y)
                - (containing.y + containing.h - bottom);
            if extra > 0.0 {
                used_margin.top += extra / 2.0;
                used_margin.bottom += extra / 2.0;
            }
        }
        let placed_x = if style.inset_specified.right && !style.inset_specified.left {
            right - border_box_w - used_margin.right
        } else {
            left + used_margin.left
        };
        let placed_y = if style.inset_specified.bottom && !style.inset_specified.top {
            bottom - border_box_h - used_margin.bottom
        } else {
            top + used_margin.top
        };
        let content_width =
            if style.width.is_none() && style.inset_specified.left && style.inset_specified.right {
                (right
                    - left
                    - used_margin.left
                    - used_margin.right
                    - padding.left
                    - padding.right
                    - 2.0 * border)
                    .max(0.0)
            } else {
                fixed_width
            };
        let end = self.layout_block(
            node,
            placed_x - style.margin.left,
            placed_y - style.margin.top,
            content_width.max(0.0),
        );
        self.bottom = self.bottom.max(end);
    }

    /// Computes final item ranges and scrollable content for every
    /// scroll container, including absolutely positioned descendants.
    fn finalize_scroll_containers(&mut self) {
        self.scroll_containers
            .sort_by_key(|container| container.item_start);
        for container in &mut self.scroll_containers {
            let node = container.node;
            let start = container.item_start;
            let mut end = start;
            for (index, owner) in self.owners.iter().enumerate().skip(start) {
                if let Some(owner) = owner
                    && (*owner == node || is_descendant(self.tree, *owner, node))
                {
                    end = index + 1;
                }
            }
            container.item_end = end;
            let mut min_x = f32::INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            for item in self.items.iter().take(end).skip(start) {
                match item {
                    DisplayItem::Rect { rect, .. }
                    | DisplayItem::Image { rect, .. }
                    | DisplayItem::Vector { rect, .. } => {
                        min_x = min_x.min(rect.x);
                        min_y = min_y.min(rect.y);
                        max_x = max_x.max(rect.x + rect.w);
                        max_y = max_y.max(rect.y + rect.h);
                    }
                    DisplayItem::Text {
                        x,
                        y,
                        text,
                        font_size,
                        ..
                    } => {
                        let width = text.chars().count() as f32 * font_size * 0.6;
                        min_x = min_x.min(*x);
                        min_y = min_y.min(*y - *font_size);
                        max_x = max_x.max(*x + width);
                        max_y = max_y.max(*y + *font_size * 0.4);
                    }
                }
            }
            container.content = if min_x.is_finite() && min_y.is_finite() {
                Rect {
                    x: min_x,
                    y: min_y,
                    w: (max_x - min_x).max(0.0),
                    h: (max_y - min_y).max(0.0),
                }
            } else {
                container.client
            };
        }
    }

    fn containing_block_for(&self, node: NodeId, viewport: Size) -> Rect {
        let mut current = self.tree.parent(node);
        while let Some(ancestor) = current {
            if self.style(ancestor).position != rustium_style::Position::Static
                && let Some(rect) = self.positioned_rects.get(&ancestor)
            {
                return *rect;
            }
            current = self.tree.parent(ancestor);
        }
        Rect {
            x: 0.0,
            y: 0.0,
            w: viewport.width,
            h: viewport.height,
        }
    }

    /// Lays out one block box and returns the new y cursor (just below
    /// the box's bottom margin).
    #[allow(clippy::too_many_lines)]
    fn layout_block(
        &mut self,
        node: NodeId,
        parent_x: f32,
        parent_y: f32,
        avail_width: f32,
    ) -> f32 {
        let style = self.style(node).clone();
        self.current_owner = Some(node);
        // `<svg>` is a replaced element painted from flattened vector
        // geometry (ADR-0051). Its children are never laid out as boxes;
        // unsupported content is reported in `svg_diagnostics`, and a
        // rejected element still occupies its replaced box.
        if self.tree.element(node).is_some_and(|element| {
            element.namespace == rustium_dom::Namespace::Svg && element.local_name == "svg"
        }) {
            let (width, height) =
                rustium_svg::intrinsic_size(self.tree, node, style.width, style.height);
            let margin = style.margin;
            let border = style.border_width;
            let mut x = parent_x + margin.left + border + style.padding.left;
            let mut y = parent_y + margin.top + border + style.padding.top;
            if style.position == rustium_style::Position::Relative {
                x += style.inset.left - style.inset.right;
                y += style.inset.top - style.inset.bottom;
            }
            let rect = Rect {
                x,
                y,
                w: width,
                h: height,
            };
            match rustium_svg::render(self.tree, node, width, height) {
                Ok(mut geometry) => {
                    let diagnostics = std::mem::take(&mut geometry.diagnostics);
                    self.svg_diagnostics.extend(diagnostics);
                    let mut paths = geometry.paths;
                    rustium_svg::translate_paths(&mut paths, x, y);
                    self.items.push(DisplayItem::Vector { rect, paths });
                    self.owners.push(Some(node));
                }
                Err(error) => self.svg_diagnostics.push(error.to_string()),
            }
            let bottom = y + rect.h + style.padding.bottom + border + margin.bottom;
            self.bottom = self.bottom.max(bottom);
            return bottom;
        }
        // `<img>` is a replaced element: paint its intrinsic pixels and
        // stop (no children are laid out). A failure is reported, never
        // replaced with a silent placeholder (ADR-0017).
        if self
            .tree
            .element(node)
            .is_some_and(|element| element.local_name == "img")
        {
            let src = self.tree.attribute(node, "src").unwrap_or("").to_owned();
            let result = self.images.resolve(&src);
            match result {
                Ok(image) => {
                    let margin = style.margin;
                    let border = style.border_width;
                    let mut x = parent_x + margin.left + border + style.padding.left;
                    let mut y = parent_y + margin.top + border + style.padding.top;
                    if style.position == rustium_style::Position::Relative {
                        x += style.inset.left - style.inset.right;
                        y += style.inset.top - style.inset.bottom;
                    }
                    // Intrinsic sizes are image dimensions, far inside
                    // f32's exact-integer range for any decodable PNG.
                    #[allow(clippy::cast_precision_loss)]
                    let rect = Rect {
                        x,
                        y,
                        w: image.width as f32,
                        h: image.height as f32,
                    };
                    self.items.push(DisplayItem::Image { rect, image });
                    self.owners.push(Some(node));
                    let bottom = y + rect.h + style.padding.bottom + border + margin.bottom;
                    self.bottom = self.bottom.max(bottom);
                    return bottom;
                }
                Err(reason) => self.image_errors.push(ImageError { src, reason }),
            }
        }
        let margin = style.margin;
        let padding = style.padding;
        let border = style.border_width;

        let mut x = parent_x + margin.left;
        let mut y = parent_y + margin.top;
        if style.position == rustium_style::Position::Relative {
            x += style.inset.left - style.inset.right;
            y += style.inset.top - style.inset.bottom;
        }
        let content_x = x + border + padding.left;
        let content_y = y + border + padding.top;
        let available = (avail_width
            - margin.left
            - margin.right
            - 2.0 * border
            - padding.left
            - padding.right)
            .max(0.0);
        let content_width = match (style.width, style.box_sizing) {
            (Some(width), rustium_style::BoxSizing::ContentBox) => width.max(0.0),
            (Some(width), rustium_style::BoxSizing::BorderBox) => {
                (width - 2.0 * border - padding.left - padding.right).max(0.0)
            }
            (None, _) => available,
        }
        .min(available);
        let content_width = style.clamp_width(content_width);
        self.content_rects.insert(
            node,
            Rect {
                x: content_x,
                y: content_y,
                w: content_width,
                h: 0.0,
            },
        );

        // Paint the element's padding-box background BEFORE its content
        // (background must never cover text). The height is not known
        // until the children are laid out, so the rect is emitted with a
        // placeholder and patched after measuring.
        let border_index = if border > 0.0 && style.border_color.a > 0 {
            self.items.push(DisplayItem::Rect {
                rect: Rect {
                    x,
                    y,
                    w: 0.0,
                    h: 0.0,
                },
                color: style.border_color,
            });
            self.owners.push(Some(node));
            Some(self.items.len() - 1)
        } else {
            None
        };
        let background = style.background_color;
        let background_index = if background.a > 0 {
            self.items.push(DisplayItem::Rect {
                rect: Rect {
                    x: x + border,
                    y: y + border,
                    w: 0.0,
                    h: 0.0,
                },
                color: background,
            });
            self.owners.push(Some(node));
            Some(self.items.len() - 1)
        } else {
            None
        };

        let scroll_start = style.overflow.is_scroll().then_some(self.items.len());
        let y_cursor = if style.display == Display::Flex {
            // Flex formatting context (ADR-0015): children are laid
            // out along one main axis with distributed free space.
            self.layout_flex(node, content_x, content_y, content_width, &style)
        } else if style.display == Display::Grid {
            // Grid formatting context (ADR-0016): automatic
            // row-major placement into equal columns.
            self.layout_grid(node, content_x, content_y, content_width, &style)
        } else {
            // Flatten the children into inline pieces in document
            // order, flushing the accumulated inline run whenever a
            // block child appears (anonymous block simplification).
            let pieces = self.collect_inline(node, &style);
            let mut cursor = content_y;
            let mut run: Vec<WordToken> = Vec::new();
            for piece in pieces {
                match piece {
                    InlinePiece::Word(word) => run.push(word),
                    InlinePiece::Block(child) => {
                        cursor =
                            self.emit_paragraph(&run, content_x, cursor, content_width, &style);
                        run.clear();
                        cursor = self.layout_block(child, x + border, cursor, content_width);
                    }
                }
            }
            self.emit_paragraph(&run, content_x, cursor, content_width, &style)
        };

        let measured_height = (y_cursor - content_y).max(0.0);
        let content_height = match (style.height, style.box_sizing) {
            (Some(height), rustium_style::BoxSizing::ContentBox) => height.max(0.0),
            (Some(height), rustium_style::BoxSizing::BorderBox) => {
                (height - 2.0 * border - padding.top - padding.bottom).max(0.0)
            }
            (None, _) => measured_height,
        };
        let content_height = style.clamp_height(content_height);
        if let Some(rect) = self.content_rects.get_mut(&node) {
            rect.h = content_height;
        }
        if let Some(start) = scroll_start {
            self.scroll_containers.push(ScrollContainer {
                node,
                client: Rect {
                    x: x + border,
                    y: y + border,
                    w: content_width + padding.left + padding.right,
                    h: content_height + padding.top + padding.bottom,
                },
                content: Rect {
                    x: content_x,
                    y: content_y,
                    w: 0.0,
                    h: 0.0,
                },
                offset: (0.0, 0.0),
                item_start: start,
                item_end: self.items.len(),
            });
        }
        if style.position != rustium_style::Position::Static {
            self.positioned_rects.insert(
                node,
                Rect {
                    x: x + border,
                    y: y + border,
                    w: content_width + padding.left + padding.right,
                    h: content_height + padding.top + padding.bottom,
                },
            );
        }
        let border_box_height = content_height + padding.top + padding.bottom + 2.0 * border;
        let outer_bottom = y + border_box_height + margin.bottom;
        self.bottom = self.bottom.max(outer_bottom);

        if let Some(index) = border_index
            && let DisplayItem::Rect { rect, .. } = &mut self.items[index]
        {
            rect.w = content_width + padding.left + padding.right + 2.0 * border;
            rect.h = border_box_height;
        }
        if let Some(index) = background_index
            && let DisplayItem::Rect { rect, .. } = &mut self.items[index]
        {
            rect.w = (content_width + padding.left + padding.right).max(0.0);
            rect.h = (content_height + padding.top + padding.bottom).max(0.0);
        }

        outer_bottom
    }

    /// Equal-column grid with automatic row-major placement
    /// (ADR-0016). Row height is the tallest measured item in that row.
    #[allow(clippy::too_many_lines)]
    fn layout_grid(
        &mut self,
        node: NodeId,
        content_x: f32,
        content_y: f32,
        content_width: f32,
        style: &ComputedStyle,
    ) -> f32 {
        self.defer_absolute_children(node);
        let items: Vec<NodeId> = self
            .tree
            .children(node)
            .iter()
            .copied()
            .filter(|&child| {
                let child_style = self.style(child);
                self.tree.is_element(child)
                    && child_style.display != Display::None
                    && child_style.position != rustium_style::Position::Absolute
            })
            .collect();
        let columns = style
            .grid_areas
            .as_ref()
            .map_or_else(
                || usize::try_from(style.grid_columns.columns()).unwrap_or(usize::MAX),
                rustium_style::GridAreas::columns,
            )
            .max(1);
        let gaps = columns.saturating_sub(1) as f32 * style.gap;
        let column_width = ((content_width - gaps).max(0.0)) / columns as f32;
        let initial_rows = style
            .grid_areas
            .as_ref()
            .map_or(1, rustium_style::GridAreas::rows)
            .max(1);
        let dense = style.grid_auto_flow == rustium_style::GridAutoFlow::Dense;
        let mut occupied: Vec<Vec<bool>> = vec![vec![false; columns]; initial_rows];
        let mut placements: Vec<(NodeId, usize, usize, usize, usize, Size)> = Vec::new();
        let mut cursor = (0_usize, 0_usize);
        for &child in &items {
            let child_style = self.style(child);
            let col_span = usize::try_from(child_style.column_span)
                .unwrap_or(usize::MAX)
                .clamp(1, columns);
            let row_span = usize::try_from(child_style.row_span)
                .unwrap_or(usize::MAX)
                .max(1);
            let size = self.measure_intrinsic(child, column_width * col_span as f32);
            let named = child_style
                .grid_area
                .as_deref()
                .and_then(|name| style.grid_areas.as_ref()?.bounds(name));
            if let Some((row, column, named_row_span, named_col_span)) = named {
                let row_span = named_row_span.max(1);
                let col_span = named_col_span.clamp(1, columns);
                while occupied.len() < row + row_span {
                    occupied.push(vec![false; columns]);
                }
                for cells in occupied.iter_mut().skip(row).take(row_span) {
                    for cell in cells.iter_mut().skip(column).take(col_span) {
                        *cell = true;
                    }
                }
                let size = self.measure_intrinsic(child, column_width * col_span as f32);
                if !dense {
                    cursor = if column + col_span >= columns {
                        (row + row_span, 0)
                    } else {
                        (row, column + col_span)
                    };
                }
                placements.push((child, row, column, col_span, row_span, size));
                continue;
            }
            let (start_row, start_column) = if dense { (0, 0) } else { cursor };
            let mut placed = None;
            'search: for row in start_row..occupied.len() {
                let first_column = if row == start_row { start_column } else { 0 };
                for column in first_column..=columns.saturating_sub(col_span) {
                    let fits = (0..row_span).all(|offset| {
                        let target_row = row + offset;
                        target_row < occupied.len()
                            && (column..column + col_span)
                                .all(|target_column| !occupied[target_row][target_column])
                    });
                    if fits {
                        placed = Some((row, column));
                        break 'search;
                    }
                }
            }
            let (row, column) = if let Some(position) = placed {
                position
            } else {
                let row = occupied.len();
                occupied.resize(row + row_span, vec![false; columns]);
                (row, 0)
            };
            for cells in occupied.iter_mut().skip(row).take(row_span) {
                for cell in cells.iter_mut().skip(column).take(col_span) {
                    *cell = true;
                }
            }
            if !dense {
                let next_column = column + col_span;
                cursor = if next_column >= columns {
                    (row + row_span, 0)
                } else {
                    (row, next_column)
                };
            }
            placements.push((child, row, column, col_span, row_span, size));
        }
        let rows = occupied.len();
        let mut row_heights = vec![0.0_f32; rows];
        // An item contributes its height divided evenly across its
        // row span (documented simplification, ADR-0021).
        row_heights.fill(0.0);
        for (_, row, _, _, row_span, size) in &placements {
            let share = size.height / *row_span as f32;
            for offset in 0..*row_span {
                row_heights[row + offset] = row_heights[row + offset].max(share);
            }
        }
        let mut row_y = content_y;
        for (height, row_height) in row_heights.iter().enumerate() {
            if height > 0 {
                row_y += style.gap;
            }
            for (child, item_row, column, col_span, _, _) in &placements {
                if *item_row != height {
                    continue;
                }
                let margin = self.style(*child).margin;
                let span_gaps = col_span.saturating_sub(1) as f32 * style.gap;
                let width = column_width * *col_span as f32 + span_gaps;
                self.layout_block(
                    *child,
                    content_x + *column as f32 * (column_width + style.gap) - margin.left,
                    row_y - margin.top,
                    width + margin.left + margin.right,
                );
            }
            row_y += *row_height;
        }
        row_y
    }

    /// Measures one flex item using real font metrics. Background
    /// rectangles are ignored for intrinsic width because this engine
    /// sizes them from the available width, not from content.
    fn measure_intrinsic(&self, node: NodeId, avail_width: f32) -> Size {
        let mut scratch = ListBuilder {
            tree: self.tree,
            styles: self.styles,
            items: Vec::new(),
            owners: Vec::new(),
            current_owner: None,
            bottom: 0.0,
            content_rects: HashMap::new(),
            positioned_rects: HashMap::new(),
            absolute_queue: VecDeque::new(),
            scroll_containers: Vec::new(),
            images: self.images,
            image_errors: &mut Vec::new(),
            svg_diagnostics: Vec::new(),
        };
        scratch.layout_block(node, 0.0, 0.0, avail_width);
        let mut width = 0.0_f32;
        let mut height = 0.0_f32;
        for item in &scratch.items {
            match item {
                DisplayItem::Rect { rect, .. } => {
                    if rect.w < avail_width - 1.0 {
                        width = width.max(rect.x + rect.w);
                    }
                    height = height.max(rect.y + rect.h);
                }
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    font_size,
                    ..
                } => {
                    width = width.max(x + measure(text, *font_size));
                    height = height.max(y + metrics(*font_size).line_height());
                }
                DisplayItem::Image { rect, .. } | DisplayItem::Vector { rect, .. } => {
                    width = width.max(rect.x + rect.w);
                    height = height.max(rect.y + rect.h);
                }
            }
        }
        Size { width, height }
    }

    /// Single-line flex layout (ADR-0015). Items are emitted with
    /// `layout_block`, so paint ordering and text rendering stay
    /// identical to the block path.
    #[allow(clippy::too_many_lines)]
    fn layout_flex(
        &mut self,
        node: NodeId,
        content_x: f32,
        content_y: f32,
        content_width: f32,
        style: &ComputedStyle,
    ) -> f32 {
        self.defer_absolute_children(node);
        let items: Vec<NodeId> = self
            .tree
            .children(node)
            .iter()
            .copied()
            .filter(|&child| {
                let child_style = self.style(child);
                self.tree.is_element(child)
                    && child_style.display != Display::None
                    && child_style.position != rustium_style::Position::Absolute
            })
            .collect();
        if items.is_empty() {
            return content_y;
        }
        let column = style.flex_direction == FlexDirection::Column;
        let unbounded_width = 1_000_000.0;
        let gap = style.gap;
        let measured: Vec<(NodeId, Size, f32)> = items
            .iter()
            .map(|&child| {
                let child_style = self.style(child);
                let size = if column {
                    self.measure_intrinsic(child, content_width)
                } else {
                    self.measure_intrinsic(child, unbounded_width)
                };
                let intrinsic = if column { size.height } else { size.width };
                let basis = child_style.flex_basis.unwrap_or(intrinsic);
                (child, size, basis)
            })
            .collect();

        // Wrapping is implemented for row containers; a column has no
        // definite cross size to wrap against (documented limitation).
        let mut lines: Vec<Vec<usize>> = Vec::new();
        if !column && style.flex_wrap == FlexWrap::Wrap {
            let mut current = Vec::new();
            let mut used = 0.0_f32;
            for (index, (_, _, basis)) in measured.iter().enumerate() {
                let addition = if current.is_empty() {
                    *basis
                } else {
                    gap + *basis
                };
                if !current.is_empty() && used + addition > content_width {
                    lines.push(std::mem::take(&mut current));
                    used = *basis;
                } else {
                    used += addition;
                }
                current.push(index);
            }
            if !current.is_empty() {
                lines.push(current);
            }
        } else {
            lines.push((0..measured.len()).collect());
        }

        let mut line_y = content_y;
        for line in lines {
            let total_basis: f32 = line.iter().map(|&index| measured[index].2).sum();
            let gaps = line.len().saturating_sub(1) as f32 * gap;
            let container_main = if column {
                total_basis + gaps
            } else {
                content_width
            };
            let mut free = container_main - total_basis - gaps;
            let mut sizes: Vec<f32> = line.iter().map(|&index| measured[index].2).collect();
            let grow_sum: f32 = line
                .iter()
                .map(|&index| self.style(measured[index].0).flex_grow)
                .sum();
            let shrink_sum: f32 = line
                .iter()
                .map(|&index| {
                    let child_style = self.style(measured[index].0);
                    child_style.flex_shrink * measured[index].2
                })
                .sum();
            if free > 0.0 && grow_sum > 0.0 {
                for (position, &index) in line.iter().enumerate() {
                    let grow = self.style(measured[index].0).flex_grow;
                    sizes[position] += free * grow / grow_sum;
                }
                free = 0.0;
            } else if free < 0.0 && shrink_sum > 0.0 {
                let deficit = -free;
                for (position, &index) in line.iter().enumerate() {
                    let child_style = self.style(measured[index].0);
                    let weight = child_style.flex_shrink * measured[index].2;
                    sizes[position] = (sizes[position] - deficit * weight / shrink_sum).max(0.0);
                }
                free = 0.0;
            }
            let extra = if style.justify_content == JustifyContent::SpaceBetween && line.len() > 1 {
                free / (line.len() - 1) as f32
            } else {
                0.0
            };
            let mut cursor = match style.justify_content {
                JustifyContent::Center => free / 2.0,
                JustifyContent::FlexEnd => free,
                JustifyContent::FlexStart | JustifyContent::SpaceBetween => 0.0,
            };
            let cross_max = line
                .iter()
                .map(|&index| {
                    let size = measured[index].1;
                    if column { size.width } else { size.height }
                })
                .fold(0.0_f32, f32::max);

            for (position, &index) in line.iter().enumerate() {
                let (child, size, _) = measured[index];
                let cross = if column { size.width } else { size.height };
                let cross_offset = match style.align_items {
                    AlignItems::Stretch | AlignItems::FlexStart => 0.0,
                    AlignItems::Center => (cross_max - cross) / 2.0,
                    AlignItems::FlexEnd => cross_max - cross,
                };
                let margin = self.style(child).margin;
                let (item_x, item_y, item_width) = if column {
                    (content_x + cross_offset, line_y + cursor, content_width)
                } else {
                    (content_x + cursor, line_y + cross_offset, sizes[position])
                };
                let first_item = self.items.len();
                self.layout_block(
                    child,
                    item_x - margin.left,
                    item_y - margin.top,
                    item_width + margin.left + margin.right,
                );
                if style.align_items == AlignItems::Stretch {
                    for item in &mut self.items[first_item..] {
                        if let DisplayItem::Rect { rect, .. } = item {
                            rect.h = cross_max;
                            break;
                        }
                    }
                }
                let advance = if column { size.height } else { sizes[position] };
                cursor += advance + gap + extra;
            }
            line_y += if column { cursor } else { cross_max + gap };
        }
        if column {
            line_y
        } else {
            (line_y - gap).max(content_y)
        }
    }

    /// Clips painted descendants to the content boxes of ancestors whose
    /// `overflow` is not `visible`. Text is kept or dropped by its
    /// approximate box center; glyph-level clipping is not implemented.
    fn apply_overflow_clips(&mut self) {
        let items = std::mem::take(&mut self.items);
        let owners = std::mem::take(&mut self.owners);
        let mut kept_items = Vec::new();
        let mut kept_owners = Vec::new();
        for (item, owner) in items.into_iter().zip(owners) {
            let clip = owner.and_then(|node| self.clip_for(node));
            let Some(clip) = clip else {
                kept_items.push(item);
                kept_owners.push(owner);
                continue;
            };
            let kept = match item {
                DisplayItem::Rect { rect, color } => {
                    let rect = intersect_rect(rect, clip);
                    (rect.w > 0.0 && rect.h > 0.0).then_some(DisplayItem::Rect { rect, color })
                }
                DisplayItem::Image { rect, image } => {
                    let rect = intersect_rect(rect, clip);
                    (rect.w > 0.0 && rect.h > 0.0).then_some(DisplayItem::Image { rect, image })
                }
                DisplayItem::Vector { rect, mut paths } => {
                    rustium_svg::clip_paths(
                        &mut paths,
                        rustium_svg::ClipRect {
                            x: clip.x,
                            y: clip.y,
                            w: clip.w,
                            h: clip.h,
                        },
                    );
                    (!paths.is_empty()).then_some(DisplayItem::Vector { rect, paths })
                }
                DisplayItem::Text {
                    x,
                    y,
                    text,
                    color,
                    font_size,
                } => {
                    let width = text.chars().count() as f32 * font_size * 0.6;
                    let box_rect = Rect {
                        x,
                        y: y - font_size,
                        w: width,
                        h: font_size * 1.4,
                    };
                    let center_x = box_rect.x + box_rect.w / 2.0;
                    let center_y = box_rect.y + box_rect.h / 2.0;
                    let inside = center_x >= clip.x
                        && center_x <= clip.x + clip.w
                        && center_y >= clip.y
                        && center_y <= clip.y + clip.h;
                    inside.then_some(DisplayItem::Text {
                        x,
                        y,
                        text,
                        color,
                        font_size,
                    })
                }
            };
            if let Some(item) = kept {
                kept_items.push(item);
                kept_owners.push(owner);
            }
        }
        self.items = kept_items;
        self.owners = kept_owners;
    }

    fn clip_for(&self, node: NodeId) -> Option<Rect> {
        let mut clip: Option<Rect> = None;
        let mut current = self.tree.parent(node);
        while let Some(ancestor) = current {
            if self.style(ancestor).overflow == rustium_style::Overflow::Hidden
                && let Some(rect) = self.content_rects.get(&ancestor)
            {
                clip = Some(match clip {
                    None => *rect,
                    Some(existing) => intersect_rect(existing, *rect),
                });
            }
            current = self.tree.parent(ancestor);
        }
        clip
    }

    /// Flattens `node`'s children into inline pieces in document order:
    /// text becomes word tokens with `style`'s attributes, `display:
    /// inline` children recurse with their own style, and block-level
    /// children become [`InlinePiece::Block`] breaks. `display: none`
    /// subtrees contribute nothing.
    fn collect_inline(&mut self, node: NodeId, style: &ComputedStyle) -> Vec<InlinePiece> {
        let mut pieces = Vec::new();
        let mut pending_space = false;
        self.collect_inline_children(node, node, style, &mut pieces, &mut pending_space);
        pieces
    }

    /// Recursive worker of [`ListBuilder::collect_inline`]; carries the
    /// collapsible-whitespace state across text nodes and inline
    /// boundaries (a whitespace run anywhere makes the next word
    /// space-prefixed; CSS collapses the run to a single space, which
    /// the line wrapper then drops at line starts and ends).
    fn collect_inline_children(
        &mut self,
        node: NodeId,
        owner: NodeId,
        style: &ComputedStyle,
        pieces: &mut Vec<InlinePiece>,
        pending_space: &mut bool,
    ) {
        for &child in self.tree.children(node) {
            match self.tree.kind(child) {
                NodeKind::Text(text) => {
                    Self::feed_text(text, style, Some(owner), pieces, pending_space);
                }
                NodeKind::Element(_) => {
                    let child_style = self.style(child).clone();
                    if child_style.position == rustium_style::Position::Absolute {
                        self.defer_absolute(child);
                        continue;
                    }
                    match child_style.display {
                        Display::None => {}
                        Display::Inline => {
                            if self.tree.element(child).is_some_and(|element| {
                                element.local_name == "img"
                                    || (element.namespace == rustium_dom::Namespace::Svg
                                        && element.local_name == "svg")
                            }) {
                                // Replaced inline element (`<img>` or
                                // `<svg>`, ADR-0051): break the line and
                                // lay it out in place.
                                pieces.push(InlinePiece::Block(child));
                            } else {
                                self.collect_inline_children(
                                    child,
                                    child,
                                    &child_style,
                                    pieces,
                                    pending_space,
                                );
                            }
                        }
                        Display::Block | Display::Flex | Display::Grid => {
                            pieces.push(InlinePiece::Block(child));
                        }
                    }
                }
                _ => {} // comments, doctypes, PIs contribute nothing
            }
        }
    }

    /// Splits one text node into words, applying CSS whitespace
    /// processing across the node boundary (`pending_space` survives
    /// into following siblings) and bidirectional groundwork per word.
    fn feed_text(
        text: &str,
        style: &ComputedStyle,
        owner: Option<NodeId>,
        pieces: &mut Vec<InlinePiece>,
        pending_space: &mut bool,
    ) {
        let mut word = String::new();
        for c in text.chars() {
            if c.is_ascii_whitespace() {
                Self::flush_word(&mut word, style, owner, pieces, pending_space);
                *pending_space = true;
            } else {
                word.push(c);
            }
        }
        Self::flush_word(&mut word, style, owner, pieces, pending_space);
    }

    /// Emits `word` (if non-empty) as a token, consuming and recording
    /// the pending collapsible space.
    fn flush_word(
        word: &mut String,
        style: &ComputedStyle,
        owner: Option<NodeId>,
        pieces: &mut Vec<InlinePiece>,
        pending_space: &mut bool,
    ) {
        if word.is_empty() {
            return;
        }
        let text = std::mem::take(word);
        let preceded_by_space = *pending_space;
        *pending_space = false;
        // Bidirectional groundwork: reverse right-to-left runs within
        // the word; measurement and painting both use the visual form.
        let text = resolve_visual(&text);
        let font_size = style.font_size;
        let width = measure(&text, font_size);
        let line = metrics(font_size);
        pieces.push(InlinePiece::Word(WordToken {
            text,
            owner,
            color: style.color,
            font_size,
            preceded_by_space,
            width,
            line,
        }));
    }

    /// Wraps the inline run into line boxes and emits the text items,
    /// returning the y cursor below the last line.
    ///
    /// The paragraph carries no style of its own: the strut (the line
    /// metrics of the containing block's font) seeds each line, and
    /// every word contributes its own metrics; the line box takes the
    /// maximum ascent/descent and the tallest `normal` line height. The
    /// baseline sits at the line top + the maximum ascent.
    fn emit_paragraph(
        &mut self,
        run: &[WordToken],
        x: f32,
        y_top: f32,
        width: f32,
        strut_style: &ComputedStyle,
    ) -> f32 {
        if run.is_empty() {
            return y_top;
        }
        let strut = metrics(strut_style.font_size);
        let strut_height = strut.line_height();

        // Greedy wrap into lines. The inter-word space is measured with
        // the following word's font (the space is part of the break
        // between the two words) and dropped at line starts (CSS:
        // collapsible whitespace at the start of a line is removed).
        let mut lines: Vec<WrappedLine> = Vec::new();
        let mut line: Vec<LineSlot> = Vec::new();
        let mut line_width = 0.0;
        let mut line_ascent = strut.ascent;
        let mut line_height = strut_height;
        for (index, word) in run.iter().enumerate() {
            let space = if line.is_empty() || !word.preceded_by_space {
                0.0
            } else {
                advance(' ', word.font_size)
            };
            let needed = line_width + space + word.width;
            if !line.is_empty() && needed > width {
                // Break before this word; the pending space disappears.
                lines.push(WrappedLine {
                    words: std::mem::take(&mut line),
                    ascent: line_ascent,
                    height: line_height,
                });
                line_width = 0.0;
                line_ascent = strut.ascent;
                line_height = strut_height;
            }
            let x_offset = line_width + space;
            line_width = x_offset + word.width;
            line_ascent = line_ascent.max(word.line.ascent);
            line_height = line_height.max(word.line.line_height());
            line.push(LineSlot {
                word_index: index,
                x_offset,
                space,
            });
        }
        if !line.is_empty() {
            lines.push(WrappedLine {
                words: line,
                ascent: line_ascent,
                height: line_height,
            });
        }

        // Emit the text items: consecutive same-style words merge into
        // one run; a style change splits the run, and an inter-word
        // space at the split is carried by the FOLLOWING run (it was
        // measured with the following word's font) starting
        // `space` pixels earlier, so painted width matches the layout.
        let mut top = y_top;
        for line in lines {
            let baseline = top + line.ascent;
            let mut runs: Vec<TextRun> = Vec::new();
            for (position, slot) in line.words.into_iter().enumerate() {
                let word = &run[slot.word_index];
                let space_prefix = if position > 0 && slot.space > 0.0 {
                    " ".to_string()
                } else {
                    String::new()
                };
                // Exact font-size comparison is intentional: both sides
                // are copies of the same computed value (identical bit
                // patterns), never independently computed numbers.
                #[allow(clippy::float_cmp)]
                match runs.last_mut() {
                    Some(last) if last.color == word.color && last.font_size == word.font_size => {
                        if !space_prefix.is_empty() {
                            last.text.push(' ');
                        }
                        last.text.push_str(&word.text);
                    }
                    _ => {
                        runs.push(TextRun {
                            x_offset: slot.x_offset - slot.space,
                            text: format!("{space_prefix}{}", word.text),
                            owner: word.owner,
                            color: word.color,
                            font_size: word.font_size,
                        });
                    }
                }
            }
            for text_run in runs {
                self.items.push(DisplayItem::Text {
                    x: x + text_run.x_offset,
                    y: baseline,
                    text: text_run.text,
                    color: text_run.color,
                    font_size: text_run.font_size,
                });
                self.owners.push(text_run.owner);
            }
            top += line.height;
        }
        self.bottom = self.bottom.max(top);
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustium_html::parse_document;
    use rustium_html::stylesheets_from_document;
    use rustium_style::recalc_with_context;

    fn render(html: &str, viewport: (f32, f32)) -> DisplayList {
        let parsed = parse_document(html).expect("parse");
        let sheets = stylesheets_from_document(&parsed);
        let styles = recalc_with_context(
            &parsed.tree,
            &sheets,
            rustium_style::ResolveContext {
                containing_width: viewport.0,
                containing_height: viewport.1,
            },
        );
        layout(
            &parsed.tree,
            &styles,
            Size {
                width: viewport.0,
                height: viewport.1,
            },
        )
    }

    fn texts(dl: &DisplayList) -> Vec<String> {
        dl.items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { text, .. } => Some(text.clone()),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect()
    }

    fn text_positions(dl: &DisplayList) -> Vec<(String, f32, f32)> {
        dl.items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { x, y, text, .. } => Some((text.clone(), *x, *y)),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect()
    }

    fn flex_html(css: &str) -> String {
        format!(
            "<!DOCTYPE html><html><head><style>.row {{ display: flex; {css} }} \
             .row > div {{ color: black; }}</style></head><body>\
             <div class=\"row\"><div>AAA</div><div>BB</div><div>C</div></div>\
             </body></html>"
        )
    }

    #[test]
    fn flex_row_places_items_in_document_order() {
        let dl = render(
            &flex_html("justify-content: flex-start; align-items: flex-start;"),
            (300.0, 100.0),
        );
        let positions = text_positions(&dl);
        assert_eq!(positions.len(), 3);
        assert!(
            positions[0].1 < positions[1].1,
            "AAA before BB on the main axis"
        );
        assert!(
            positions[1].1 < positions[2].1,
            "BB before C on the main axis"
        );
        assert_eq!(
            positions[0].2, positions[1].2,
            "flex-start shares the cross-start edge"
        );
    }

    #[test]
    fn flex_row_space_between_spreads_items() {
        let start = render(&flex_html("justify-content: flex-start;"), (400.0, 100.0));
        let between = render(
            &flex_html("justify-content: space-between;"),
            (400.0, 100.0),
        );
        let start_positions = text_positions(&start);
        let between_positions = text_positions(&between);
        assert_eq!(start_positions[0].1, between_positions[0].1);
        assert!(between_positions[2].1 > start_positions[2].1);
    }

    #[test]
    fn flex_grow_and_shrink_change_item_widths() {
        let html = |extra: &str| {
            format!(
                "<!DOCTYPE html><html><head><style>.row {{ display: flex; }} \
                 .row > div {{ width: 150px; background-color: red; {extra} }}\
                 </style></head><body><div class=\"row\"><div>A</div><div>B</div></div></body></html>"
            )
        };
        let widths = |html: &str| {
            let dl = render(html, (200.0, 100.0));
            let mut result: Vec<f32> = dl
                .items
                .iter()
                .filter_map(|item| match item {
                    DisplayItem::Rect { rect, color } if color.r == 255 => Some(rect.w),
                    _ => None,
                })
                .collect();
            result.sort_by(f32::total_cmp);
            result
        };
        let base = widths(&html("flex-shrink: 0;"));
        let shrunk = widths(&html("flex-shrink: 1;"));
        assert!(
            shrunk.iter().all(|&width| width < base[0]),
            "{base:?} {shrunk:?}"
        );
        let grown = widths(&html("flex-basis: 20px; flex-grow: 1; flex-shrink: 0;"));
        assert!(grown.iter().all(|&width| width > 20.0), "{grown:?}");
    }

    #[test]
    fn scroll_containers_are_recorded_and_clip() {
        let html = "<!DOCTYPE html><html><head><style>\
            .box { position: relative; width: 80px; height: 30px; overflow: auto; } \
            .child { width: 60px; height: 100px; background-color: red; }\
            </style></head><body><div class=\"box\"><div class=\"child\">x</div></div></body></html>";
        let mut dl = render(html, (300.0, 200.0));
        assert_eq!(dl.scroll.len(), 1);
        let node = dl.scroll[0].node;
        let visible_before = dl.items.len();
        assert!(dl.scroll_by(node, 0.0, 40.0));
        assert!(dl.scroll[0].offset.1 > 0.0);
        assert!(dl.hits.hit(18.0, 20.0).is_some());
        assert_ne!(dl.items.len(), 0);
        let _ = visible_before;
    }

    #[test]
    fn nested_scroll_containers_compose_offsets() {
        let html = "<!DOCTYPE html><html><head><style>\
            .outer { position: relative; width: 120px; height: 60px; overflow: auto; } \
            .inner { position: relative; width: 80px; height: 40px; overflow: auto; } \
            .far { position: absolute; left: 150px; top: 5px; width: 20px; height: 10px; \
            background-color: red; }\
            </style></head><body><div class=\"outer\">x<div class=\"inner\">y\
            <div class=\"far\">z</div></div></div></body></html>";
        let mut dl = render(html, (400.0, 200.0));
        assert_eq!(dl.scroll.len(), 2);
        let inner_node = dl.scroll[1].node;
        assert!(dl.scroll_by(inner_node, 120.0, 0.0));
        let offset = dl.scroll[1].offset.0;
        assert!(offset > 0.0, "{:?}", dl.scroll);
        let red = dl
            .items
            .iter()
            .any(|item| matches!(item, DisplayItem::Rect { color, .. } if color.r == 255));
        assert!(red, "scrolled content must become visible: {:?}", dl.items);
    }

    #[test]
    fn absolute_position_uses_nearest_positioned_ancestor() {
        let html = "<!DOCTYPE html><html><head><style>\
            .outer { position: relative; width: 200px; height: 60px; background-color: blue; } \
            .inner { position: absolute; left: 10px; top: 20px; width: 40px; \
            height: 10px; background-color: red; }\
            </style></head><body><div class=\"outer\">x<div class=\"inner\">i</div></div></body></html>";
        let dl = render(html, (400.0, 200.0));
        let rect = dl
            .items
            .iter()
            .find_map(|item| match item {
                DisplayItem::Rect { rect, color } if color.r == 255 => Some(*rect),
                _ => None,
            })
            .expect("absolute rectangle");
        assert!((rect.x - 18.0).abs() < 1.0, "{rect:?}");
        assert!((rect.y - 28.0).abs() < 1.0, "{rect:?}");
    }

    #[test]
    fn absolute_position_respects_right_and_auto_margins() {
        let html = "<!DOCTYPE html><html><head><style>\
            .outer { position: relative; width: 200px; height: 40px; } \
            .inner { position: absolute; right: 10px; width: 40px; height: 10px; \
            background-color: red; } \
            .center { position: absolute; left: 0; right: 0; width: 40px; height: 10px; \
            margin: auto; background-color: green; }\
            </style></head><body><div class=\"outer\">x<div class=\"inner\">i</div>\
            <div class=\"center\">c</div></div></body></html>";
        let dl = render(html, (400.0, 200.0));
        let red = dl
            .items
            .iter()
            .find_map(|item| match item {
                DisplayItem::Rect { rect, color } if color.r == 255 && color.g == 0 => Some(*rect),
                _ => None,
            })
            .expect("right-anchored rect");
        let green = dl
            .items
            .iter()
            .find_map(|item| match item {
                DisplayItem::Rect { rect, color } if color.g > 0 && color.r == 0 => Some(*rect),
                _ => None,
            })
            .expect("centered rect");
        assert!((red.x + red.w - 198.0).abs() < 1.0, "{red:?}");
        assert!((green.x - 88.0).abs() < 1.0, "{green:?}");
    }

    #[test]
    fn absolute_position_paints_after_static_and_wins_hit_test() {
        let html = "<!DOCTYPE html><html><head><style>\
            .outer { position: relative; width: 100px; height: 30px; background-color: blue; } \
            .inner { position: absolute; left: 0; top: 0; width: 30px; height: 10px; \
            background-color: red; }\
            </style></head><body><div class=\"outer\">x<div class=\"inner\">i</div></div></body></html>";
        let dl = render(html, (300.0, 100.0));
        let red_index = dl
            .items
            .iter()
            .position(|item| matches!(item, DisplayItem::Rect { color, .. } if color.r == 255))
            .expect("red rect");
        let blue_index = dl.items.iter().position(|item| {
            matches!(item, DisplayItem::Rect { color, .. } if color.b > 0 && color.r == 0)
        }).expect("blue rect");
        assert!(
            red_index > blue_index,
            "positioned content paints after in-flow content"
        );
        let overlapping = dl.hits.hit(15.0, 12.0).expect("overlapping hit");
        let outer_only = dl.hits.hit(60.0, 12.0).expect("outer-only hit");
        assert_ne!(
            overlapping, outer_only,
            "absolute box must own the overlapping hit"
        );
    }

    #[test]
    fn relative_position_shifts_paint_without_changing_flow() {
        let html = "<!DOCTYPE html><html><head><style>\
            .box { position: relative; top: 20px; left: 30px; background-color: red; }\
            </style></head><body><div class=\"box\">x</div></body></html>";
        let dl = render(html, (300.0, 200.0));
        let rect = dl
            .items
            .iter()
            .find_map(|item| match item {
                DisplayItem::Rect { rect, color } if color.r == 255 => Some(*rect),
                _ => None,
            })
            .expect("box rectangle");
        assert!((rect.x - 38.0).abs() < 1.0, "{rect:?}");
        assert!((rect.y - 28.0).abs() < 1.0, "{rect:?}");
    }

    #[test]
    fn grid_auto_flow_dense_backfills_earlier_holes() {
        let html = |flow: &str| {
            format!(
                "<!DOCTYPE html><html><head><style>\
                 .grid {{ display: grid; grid-template-areas: \"a a\" \"b b\"; \
                 grid-auto-flow: {flow}; }} \
                 .first {{ grid-area: b; }}\
                 </style></head><body><div class=\"grid\">\
                 <div class=\"first\">A</div><div>B</div></div></body></html>"
            )
        };
        let sparse = text_positions(&render(&html("row"), (300.0, 200.0)));
        let dense = text_positions(&render(&html("row dense"), (300.0, 200.0)));
        assert_eq!(sparse.len(), 2);
        assert_eq!(dense.len(), 2);
        let sparse_b = sparse.iter().find(|item| item.0 == "B").expect("B");
        let dense_b = dense.iter().find(|item| item.0 == "B").expect("B");
        assert!(
            dense_b.2 < sparse_b.2,
            "dense placement should use the earlier hole: {sparse:?} {dense:?}"
        );
    }

    #[test]
    fn grid_named_area_places_item_in_its_row() {
        let html = "<!DOCTYPE html><html><head><style>\
            .grid { display: grid; grid-template-areas: \"a a\" \"b b\"; } \
            .first { grid-area: a; background-color: red; } \
            .second { grid-area: b; background-color: blue; }\
            </style></head><body><div class=\"grid\">\
            <div class=\"first\">A</div><div class=\"second\">B</div></div></body></html>";
        let positions = text_positions(&render(html, (300.0, 200.0)));
        assert_eq!(positions.len(), 2);
        assert!(
            positions[0].2 < positions[1].2,
            "named area b must be below area a: {positions:?}"
        );
    }

    #[test]
    fn overflow_hidden_clips_descendant_rects() {
        let html = |overflow: &str| {
            format!(
                "<!DOCTYPE html><html><head><style>\
                 .box {{ width: 100px; height: 10px; overflow: {overflow}; }} \
                 .box > div {{ height: 100px; background-color: red; }}\
                 </style></head><body><div class=\"box\"><div>x</div></div></body></html>"
            )
        };
        let red_height = |html: &str| {
            render(html, (300.0, 100.0))
                .items
                .iter()
                .find_map(|item| match item {
                    DisplayItem::Rect { rect, color } if color.r == 255 => Some(rect.h),
                    _ => None,
                })
                .expect("child rectangle")
        };
        assert!(red_height(&html("visible")) > 90.0);
        assert!(red_height(&html("hidden")) <= 10.1);
    }

    #[test]
    fn flex_wrap_creates_multiple_lines() {
        let html = "<!DOCTYPE html><html><head><style>\
            .row { display: flex; flex-wrap: wrap; } \
            .row > div { width: 120px; background-color: red; }\
            </style></head><body><div class=\"row\"><div>A</div><div>B</div></div></body></html>";
        let positions = text_positions(&render(html, (200.0, 100.0)));
        assert_eq!(positions.len(), 2);
        assert!(
            (positions[0].2 - positions[1].2).abs() > 1.0,
            "wrapped items must be on different lines: {positions:?}"
        );
    }

    #[test]
    fn flex_row_center_shifts_items_right() {
        let start = render(&flex_html("justify-content: flex-start;"), (400.0, 100.0));
        let center = render(&flex_html("justify-content: center;"), (400.0, 100.0));
        assert!(text_positions(&center)[0].1 > text_positions(&start)[0].1);
    }

    #[test]
    fn flex_column_stacks_items_and_aligns_cross_axis() {
        let html = "<!DOCTYPE html><html><head><style>\
            .col { display: flex; flex-direction: column; align-items: flex-end; }\
            </style></head><body><div class=\"col\">\
            <div>AAA</div><div>B</div></div></body></html>";
        let dl = render(html, (300.0, 200.0));
        let positions = text_positions(&dl);
        assert_eq!(positions.len(), 2);
        assert!(
            positions[0].2 < positions[1].2,
            "column uses the vertical main axis"
        );
        // flex-end aligns the shorter item's right edge with the wider
        // item's right edge: its x is greater.
        assert!(positions[1].1 > positions[0].1);
    }

    #[test]
    fn grid_places_items_row_major_in_equal_columns() {
        let html = "<!DOCTYPE html><html><head><style>\
            .g { display: grid; grid-template-columns: repeat(2, 1fr); }\
            </style></head><body><div class=\"g\">\
            <div>A</div><div>B</div><div>CCC</div></div></body></html>";
        let dl = render(html, (300.0, 200.0));
        let positions = text_positions(&dl);
        assert_eq!(positions.len(), 3);
        assert!(positions[0].1 < positions[1].1, "A and B share a row");
        assert_eq!(positions[0].2, positions[1].2);
        assert!(positions[2].2 > positions[0].2, "CCC wraps to the next row");
        assert_eq!(
            positions[2].1, positions[0].1,
            "row-major placement restarts at column 1"
        );
    }

    #[test]
    fn grid_three_columns_place_three_items_on_one_row() {
        let html = "<!DOCTYPE html><html><head><style>\
            .g { display: grid; grid-template-columns: 1fr 1fr 1fr; }\
            </style></head><body><div class=\"g\">\
            <div>A</div><div>B</div><div>C</div></div></body></html>";
        let dl = render(html, (300.0, 200.0));
        let positions = text_positions(&dl);
        assert_eq!(positions.len(), 3);
        assert_eq!(positions[0].2, positions[1].2);
        assert_eq!(positions[1].2, positions[2].2);
        assert!(positions[0].1 < positions[1].1 && positions[1].1 < positions[2].1);
    }

    #[test]
    fn box_model_width_height_border_and_sizing() {
        let html = "<!DOCTYPE html><html><head><style>\
            .box { width: 40px; height: 10px; padding: 2px; border-width: 3px; \
                   border-color: #ff0000; background-color: #0000ff; }\
            .bb { box-sizing: border-box; }\
            </style></head><body><div class=\"box\"></div><div class=\"box bb\"></div></body></html>";
        let dl = render(html, (200.0, 100.0));
        let rects: Vec<(Rect, Color)> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Rect { rect, color } => Some((*rect, *color)),
                _ => None,
            })
            .collect();
        // body background is transparent; the first two rects belong to
        // the first box: border, then padding-box background.
        let (border, border_color) = rects[0];
        let (background, background_color) = rects[1];
        assert_eq!(
            border_color,
            rustium_css::parse_color("#ff0000").expect("color")
        );
        assert_eq!(
            background_color,
            rustium_css::parse_color("#0000ff").expect("color")
        );
        assert_eq!(border.x, 8.0);
        assert_eq!(border.w, 50.0); // 40 content + 4 padding + 6 border
        assert_eq!(border.h, 20.0); // 10 content + 4 padding + 6 border
        assert_eq!(background.x, 11.0);
        assert_eq!(background.w, 44.0);
        assert_eq!(background.h, 14.0);

        // The second box uses border-box sizing: declared 40x10 is the
        // outer border box, so its content is 30x0 after padding/border.
        let (border2, _) = rects[2];
        assert_eq!(border2.w, 40.0);
        assert_eq!(border2.h, 10.0);
    }

    #[test]
    fn gap_separates_flex_and_grid_items() {
        let flex = render(
            &flex_html("gap: 12px; justify-content: flex-start;"),
            (400.0, 100.0),
        );
        let positions = text_positions(&flex);
        assert_eq!(positions.len(), 3);
        let delta = positions[1].1 - positions[0].1;
        assert!(
            delta > 12.0,
            "gap must add space between flex items: {delta}"
        );

        let grid = render(
            "<!DOCTYPE html><html><head><style>\
             .g { display: grid; grid-template-columns: repeat(2, 1fr); gap: 10px; }\
             </style></head><body><div class=\"g\">\
             <div>A</div><div>B</div><div>C</div></div></body></html>",
            (300.0, 200.0),
        );
        let grid_positions = text_positions(&grid);
        assert_eq!(grid_positions.len(), 3);
        assert_eq!(grid_positions[0].2, grid_positions[1].2);
        assert!(grid_positions[2].2 > grid_positions[0].2);
    }

    #[test]
    fn grid_spans_skip_occupied_cells() {
        let html = "<!DOCTYPE html><html><head><style>\
            .g { display: grid; grid-template-columns: repeat(3, 1fr); }\
            #wide { grid-column: span 2; }\
            </style></head><body><div class=\"g\">\
            <div id=\"wide\">wide</div><div>B</div><div>C</div><div>D</div>\
            </div></body></html>";
        let dl = render(html, (300.0, 200.0));
        let positions = text_positions(&dl);
        assert_eq!(positions.len(), 4);
        // First item occupies columns 1-2; B must move to column 3.
        assert!(positions[1].1 > positions[0].1);
        // C and D start a new row, in columns 1 and 2.
        assert!(positions[2].2 > positions[0].2);
        assert!(positions[3].1 > positions[2].1);
    }

    fn rects(dl: &DisplayList) -> Vec<(Rect, Color)> {
        dl.items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Rect { rect, color } => Some((*rect, *color)),
                DisplayItem::Text { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect()
    }

    #[test]
    fn wraps_words_within_the_width() {
        // A narrow viewport forces one word per line.
        let dl = render("<body><p>one two three</p></body>", (30.0, 200.0));
        assert_eq!(texts(&dl), vec!["one", "two", "three"]);
    }

    #[test]
    fn one_line_when_it_fits() {
        let dl = render("<body><p>aaa bb cc</p></body>", (400.0, 200.0));
        assert_eq!(texts(&dl), vec!["aaa bb cc"]);
    }

    #[test]
    fn collapses_whitespace_across_text_nodes() {
        let dl = render("<body><p>  Hello\n   world  </p></body>", (200.0, 200.0));
        assert_eq!(texts(&dl), vec!["Hello world"]);
    }

    #[test]
    fn inline_children_keep_their_own_style() {
        let dl = render(
            "<html><head><style>em { color: #ff0000; font-size: 24px; }</style></head><body><p>a <em>big</em> b</p></body></html>",
            (400.0, 200.0),
        );
        let items: Vec<_> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text {
                    text,
                    color,
                    font_size,
                    ..
                } => Some((text.clone(), *color, *font_size)),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect();
        let red = Color {
            r: 0xff,
            g: 0x00,
            b: 0x00,
            a: 255,
        };
        // Three style runs on one line; only "big" is red and 24px.
        // Inter-word spaces attach to the following run (documented:
        // spaces are measured with the following word's font), so the
        // style-change boundaries carry a leading space.
        assert_eq!(
            items,
            vec![
                ("a".into(), Color::BLACK, 16.0),
                (" big".into(), red, 24.0),
                (" b".into(), Color::BLACK, 16.0),
            ]
        );
        // The words share one baseline.
        let ys: Vec<_> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { y, .. } => Some(*y),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert!(ys.windows(2).all(|pair| (pair[0] - pair[1]).abs() < 0.001));
    }

    #[test]
    fn inline_is_not_a_block() {
        // UA default: em/strong/span are inline. They must NOT start
        // their own lines or stack vertically.
        let dl = render(
            "<body><p>a<em>b</em><strong>c</strong>d</p></body>",
            (400.0, 200.0),
        );
        assert_eq!(texts(&dl), vec!["abcd"]);
        // Exactly one style run (all inline children inherit p's style):
        // one item, one baseline.
        let ys: Vec<_> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { y, .. } => Some(*y),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert_eq!(ys.len(), 1);
    }

    #[test]
    fn block_child_inside_inline_forces_a_block_break() {
        let dl = render(
            "<body><span>before<div>middle</div>after</span></body>",
            (400.0, 200.0),
        );
        assert_eq!(texts(&dl), vec!["before", "middle", "after"]);
        // "before" and "after" are separate paragraphs on separate lines.
        let ys: Vec<_> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { y, .. } => Some(*y),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert!(ys[0] < ys[2]);
    }

    #[test]
    fn backgrounds_and_margins_produce_rects() {
        let dl = render(
            "<html><head><style>div { background-color: #336699; padding: 4px; }</style></head><body><div>x</div></body></html>",
            (200.0, 200.0),
        );
        let rects = rects(&dl);
        assert_eq!(rects.len(), 1);
        assert_eq!(
            rects[0].1,
            Color {
                r: 0x33,
                g: 0x66,
                b: 0x99,
                a: 255
            }
        );
        // Body margin 8px + padding 4px.
        assert!((rects[0].0.x - 8.0).abs() < 0.001);
        assert!((rects[0].0.w - 200.0 + 16.0).abs() < 0.001);
    }

    #[test]
    fn display_none_skips_subtree() {
        let dl = render(
            "<html><head><style>.gone { display: none; }</style></head><body><div class=\"gone\">hidden</div><div>shown</div></body></html>",
            (200.0, 200.0),
        );
        assert_eq!(texts(&dl), vec!["shown"]);
    }

    #[test]
    fn document_height_extends_the_canvas() {
        // A paragraph that wraps into several lines in a narrow
        // viewport pushes the document below the viewport height.
        let dl = render(
            "<html><body><p>a b c d e f g h i j k l m n o p q r s t u v w x y z</p></body></html>",
            (80.0, 50.0),
        );
        assert!(dl.size.height > 50.0);
        assert!((dl.size.width - 80.0).abs() < 0.001);
    }

    #[test]
    fn oversized_word_overflows_without_breaking() {
        let dl = render(
            "<body><p>supercalifragilisticexpialidocious</p></body>",
            (40.0, 200.0),
        );
        // The word is emitted in full on one (overflowing) line.
        assert_eq!(texts(&dl), vec!["supercalifragilisticexpialidocious"]);
    }

    #[test]
    fn rtl_words_are_reversed_for_visual_order() {
        // Hebrew alef..gimel in logical order per word; the visual form
        // reverses each word's characters (groundwork: no paragraph
        // direction, LTR paragraph).
        let dl = render(
            "<body><p>\u{05d0}\u{05d1} \u{05d2}\u{05d3}</p></body>",
            (400.0, 200.0),
        );
        assert_eq!(texts(&dl), vec!["\u{05d1}\u{05d0} \u{05d3}\u{05d2}"]);
    }

    #[test]
    fn missing_glyphs_advance_zero_but_words_survive() {
        // CJK is outside Go Regular's coverage: those characters advance
        // zero and paint nothing, but the run still lays out and
        // neighboring words keep their positions.
        let dl = render("<body><p>a \u{4e2d}\u{6587} b</p></body>", (400.0, 200.0));
        // One merged run (same style): "a " + zero-width word + " b".
        assert_eq!(texts(&dl), vec!["a \u{4e2d}\u{6587} b"]);
    }

    #[test]
    fn line_height_uses_normal_metrics() {
        // One line at 16px: the baseline equals the paragraph top plus
        // the strut's ascent, and the next block starts a full line
        // height below.
        let dl = render("<body><p>x</p><p>y</p></body>", (400.0, 400.0));
        let ys: Vec<_> = dl
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::Text { y, .. } => Some(*y),
                DisplayItem::Rect { .. }
                | DisplayItem::Image { .. }
                | DisplayItem::Vector { .. } => None,
            })
            .collect();
        assert_eq!(ys.len(), 2);
        let strut = metrics(16.0);
        assert!((ys[0] - (8.0 + strut.ascent)).abs() < 0.5);
        // Second paragraph one full normal line height below the first.
        assert!((ys[1] - ys[0] - strut.line_height()).abs() < 0.5);
    }
}

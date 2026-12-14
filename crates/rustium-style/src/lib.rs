//! `rustium-style` — selector matching and the cascade.
//!
//! This crate computes styles: it matches stylesheet selectors against the
//! DOM and applies the cascade, inheritance and defaults to produce the
//! computed style values the layout engine consumes.
//!
//! **Owns**
//! - Selector matching (complex selectors: compounds joined by
//!   descendant/child/sibling combinators, attribute selectors,
//!   pseudo-classes), cascade resolution over origin+importance,
//!   specificity and source order, inheritance policy per property, and
//!   the [`ComputedStyle`] representation.
//!
//! **Non-goals**
//! - CSS syntax parsing (that is `rustium-css`).
//! - Any knowledge of geometry or rendering.
//!
//! Phase 3 status: complex selector matching (all four combinators,
//! attribute selectors, the pseudo-classes `:first-child`, `:last-child`,
//! `:root`, `:empty`, `:not(…)`), the full cascade sort per CSS
//! Cascading Level 4 over the implemented origins (user-agent and
//! author; user stylesheets do not exist yet) with `!important`, and
//! per-property inheritance/initial/computed/used-value documentation
//! (see `docs/css.md`). No invalidation/incremental recalc yet — every
//! change re-runs [`recalc`] over the whole document.

use std::collections::HashMap;

use rustium_css::{
    AttributeMatcher, Color, Combinator, CompoundSelector, Length, PseudoClass, Px, Selector,
    Sides, SimpleSelector, Stylesheet, Value,
};
use rustium_dom::{NodeId, NodeKind, Tree};

/// Version of the `rustium-style` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Contents of a used `box-sizing` declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BoxSizing {
    /// `width`/`height` apply to the content box (initial).
    #[default]
    ContentBox,
    /// `width`/`height` include padding and border.
    BorderBox,
}

/// How an element participates in layout (implemented subset: block,
/// inline or none; `inline-block` maps to inline — a documented
/// simplification, see `docs/css.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    /// Normal block box.
    #[default]
    Block,
    /// An inline box: the element's content flows into its parent
    /// block's line boxes (text, images; no block-level boxes yet — a
    /// block child of an inline element forces a block break, the
    /// simplest form of CSS anonymous boxes).
    Inline,
    /// A flex container: children are laid out along one main axis
    /// (Phase 9, ADR-0015).
    Flex,
    /// A grid container: children fill equal columns in row-major
    /// order (Phase 9, ADR-0016).
    Grid,
    /// Element and its subtree are not laid out or painted.
    None,
}

/// Equal-column grid template, reduced from `grid-template-columns`.
/// The Phase 9 subset supports only `repeat(N, 1fr)` and N × `1fr`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridColumns {
    columns: u32,
}

impl GridColumns {
    /// Builds a template with `columns` equal columns (clamped to 1..=12).
    #[must_use]
    pub const fn new(columns: u32) -> Self {
        Self {
            columns: if columns == 0 {
                1
            } else if columns > 12 {
                12
            } else {
                columns
            },
        }
    }

    /// The number of equal columns.
    #[must_use]
    pub const fn columns(&self) -> u32 {
        self.columns
    }
}

impl Default for GridColumns {
    fn default() -> Self {
        Self::new(1)
    }
}

/// Named areas declared by `grid-template-areas`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridAreas {
    rows: Vec<Vec<String>>,
}

impl GridAreas {
    /// Builds an area map, dropping malformed (non-rectangular) rows.
    #[must_use]
    pub fn new(rows: Vec<Vec<String>>) -> Self {
        let width = rows.first().map_or(0, Vec::len);
        let rows = rows
            .into_iter()
            .filter(|row| row.len() == width && width > 0)
            .collect();
        Self { rows }
    }

    /// Number of columns in the template.
    #[must_use]
    pub fn columns(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    /// Number of rows in the template.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Bounds `(row, column, row_span, column_span)` of a named area.
    #[must_use]
    pub fn bounds(&self, name: &str) -> Option<(usize, usize, usize, usize)> {
        let mut found: Option<(usize, usize, usize, usize)> = None;
        for (row_index, row) in self.rows.iter().enumerate() {
            for (column_index, cell) in row.iter().enumerate() {
                if cell == name {
                    let (start_row, start_column, _, _) =
                        found.unwrap_or((row_index, column_index, 1, 1));
                    found = Some((
                        start_row.min(row_index),
                        start_column.min(column_index),
                        row_index + 1 - start_row.min(row_index),
                        column_index + 1 - start_column.min(column_index),
                    ));
                }
            }
        }
        found
    }
}

/// Item placement order in a grid container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
    /// Leave earlier holes empty (initial).
    #[default]
    Row,
    /// Fill earlier holes with later items that fit.
    Dense,
}

/// The main axis of a flex container. Reverse directions are not
/// implemented in the Phase 9 subset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexDirection {
    /// Left to right.
    #[default]
    Row,
    /// Top to bottom.
    Column,
}

/// Box positioning mode. Only `static` and `relative` affect layout
/// today; `absolute` is parsed but treated as static (documented).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    /// Normal flow (initial).
    #[default]
    Static,
    /// Offset from the normal-flow position.
    Relative,
    /// Parsed but not yet taken out of flow.
    Absolute,
}

/// How overflowing content is handled. `auto`/`scroll` currently clip
/// like `hidden`; scrollbars and scrolling are not implemented yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow {
    /// Content may paint outside the box (initial).
    #[default]
    Visible,
    /// Content outside the box is clipped.
    Hidden,
    /// Clipping with a future scrollbar (currently clips only).
    Auto,
    /// Clipping with a future scrollbar (currently clips only).
    Scroll,
}

impl Overflow {
    /// Whether this value clips descendant paint.
    #[must_use]
    pub const fn clips(self) -> bool {
        !matches!(self, Self::Visible)
    }

    /// Whether this value establishes a scroll container.
    #[must_use]
    pub const fn is_scroll(self) -> bool {
        matches!(self, Self::Auto | Self::Scroll)
    }
}

/// Whether flex items may wrap onto multiple lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlexWrap {
    /// Single line (initial value).
    #[default]
    NoWrap,
    /// Pack items into as many lines as needed.
    Wrap,
}

/// Main-axis free-space distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JustifyContent {
    /// Items at the start (initial value).
    #[default]
    FlexStart,
    /// Items centered.
    Center,
    /// Items at the end.
    FlexEnd,
    /// Equal gaps between items (no gap on the outer edges).
    SpaceBetween,
}

/// Cross-axis alignment of flex items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignItems {
    /// Fill the container's cross size (initial value).
    #[default]
    Stretch,
    /// Items at the cross-start edge.
    FlexStart,
    /// Items centered on the cross axis.
    Center,
    /// Items at the cross-end edge.
    FlexEnd,
}

/// Margins or paddings in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Spacing {
    /// Top side.
    pub top: Px,
    /// Right side.
    pub right: Px,
    /// Bottom side.
    pub bottom: Px,
    /// Left side.
    pub left: Px,
}

/// Declarations collected for one element before defaulting/inheritance.
#[derive(Debug, Clone, Default)]
struct DeclaredValues {
    color: Option<Color>,
    background_color: Option<Color>,
    font_size: Option<Length>,
    margin: Option<Sides<Length>>,
    padding: Option<Sides<Length>>,
    display: Option<Display>,
    flex_direction: Option<FlexDirection>,
    flex_wrap: Option<FlexWrap>,
    flex_grow: Option<f32>,
    flex_shrink: Option<f32>,
    flex_basis: Option<Length>,
    justify_content: Option<JustifyContent>,
    align_items: Option<AlignItems>,
    grid_columns: Option<GridColumns>,
    grid_areas: Option<GridAreas>,
    grid_area: Option<String>,
    grid_auto_flow: Option<GridAutoFlow>,
    gap: Option<Length>,
    column_span: Option<u32>,
    row_span: Option<u32>,
    width: Option<Length>,
    height: Option<Length>,
    min_width: Option<Length>,
    max_width: Option<Length>,
    min_height: Option<Length>,
    max_height: Option<Length>,
    border_width: Option<Length>,
    border_color: Option<Color>,
    box_sizing: Option<BoxSizing>,
    overflow: Option<Overflow>,
    position: Option<Position>,
    inset: Option<Sides<Length>>,
    inset_specified: Sides<bool>,
    margin_auto: Option<Sides<bool>>,
}

/// The fully resolved style of one element.
///
/// All fields are filled: inheritance and initial values have been
/// applied. This is what layout consumes. For every implemented property
/// the computed and used values coincide (see `docs/css.md`).
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedStyle {
    /// Foreground (text) color. Inherited.
    pub color: Color,
    /// Background color. Not inherited; initial: transparent.
    pub background_color: Color,
    /// Font size in CSS pixels. Inherited; initial: 16.
    pub font_size: Px,
    /// Margins. Not inherited; initial: 0.
    pub margin: Spacing,
    /// Paddings. Not inherited; initial: 0.
    pub padding: Spacing,
    /// Display value. Not inherited; initial: block.
    pub display: Display,
    /// Flex main axis. Not inherited; initial: row.
    pub flex_direction: FlexDirection,
    /// Whether items wrap. Not inherited; initial: nowrap.
    pub flex_wrap: FlexWrap,
    /// Main-axis growth factor. Not inherited; initial: 0.
    pub flex_grow: f32,
    /// Main-axis shrink factor. Not inherited; initial: 1.
    pub flex_shrink: f32,
    /// Preferred main size before grow/shrink (`None` = intrinsic).
    pub flex_basis: Option<Px>,
    /// Flex main-axis distribution. Not inherited; initial: flex-start.
    pub justify_content: JustifyContent,
    /// Flex cross-axis alignment. Not inherited; initial: stretch.
    pub align_items: AlignItems,
    /// Equal-column grid template. Not inherited; initial: 1 column.
    pub grid_columns: GridColumns,
    /// Named grid areas from `grid-template-areas`.
    pub grid_areas: Option<GridAreas>,
    /// Named area assigned to this item by `grid-area`.
    pub grid_area: Option<String>,
    /// Auto-placement order.
    pub grid_auto_flow: GridAutoFlow,
    /// Gap between flex/grid items in CSS pixels (Phase 9, ADR-0020).
    pub gap: Px,
    /// `grid-column: span N` (clamped to the column count).
    pub column_span: u32,
    /// `grid-row: span N`.
    pub row_span: u32,
    /// Declared content/preferred width in CSS pixels (`None` = auto).
    pub width: Option<Px>,
    /// Declared content/preferred height in CSS pixels (`None` = auto).
    pub height: Option<Px>,
    /// Resolved minimum content width (`None` = no minimum).
    pub min_width: Option<Px>,
    /// Resolved maximum content width (`None` = no maximum).
    pub max_width: Option<Px>,
    /// Resolved minimum content height (`None` = no minimum).
    pub min_height: Option<Px>,
    /// Resolved maximum content height (`None` = no maximum).
    pub max_height: Option<Px>,
    /// Uniform border width in CSS pixels (initial: 0).
    pub border_width: Px,
    /// Uniform border color (initial: transparent).
    pub border_color: Color,
    /// Interpretation of declared width/height (initial: content-box).
    pub box_sizing: BoxSizing,
    /// Overflow handling for descendants (initial: visible).
    pub overflow: Overflow,
    /// Positioning mode (initial: static).
    pub position: Position,
    /// Resolved offsets for relatively positioned boxes.
    pub inset: Spacing,
    /// Which inset sides were explicitly declared (needed by absolute
    /// positioning to distinguish `auto` from declared zero).
    pub inset_specified: Sides<bool>,
    /// Which margins are `auto` (used by absolute centering).
    pub margin_auto: Sides<bool>,
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self::initial()
    }
}

impl ComputedStyle {
    /// The initial style of the root (no parent to inherit from).
    #[must_use]
    pub fn initial() -> Self {
        Self {
            color: Color::BLACK,
            background_color: Color::TRANSPARENT,
            font_size: INITIAL_FONT_SIZE,
            margin: Spacing::default(),
            padding: Spacing::default(),
            display: Display::Block,
            flex_direction: FlexDirection::default(),
            flex_wrap: FlexWrap::default(),
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: None,
            justify_content: JustifyContent::default(),
            align_items: AlignItems::default(),
            grid_columns: GridColumns::default(),
            grid_areas: None,
            grid_area: None,
            grid_auto_flow: GridAutoFlow::default(),
            gap: 0.0,
            column_span: 1,
            row_span: 1,
            width: None,
            height: None,
            min_width: None,
            max_width: None,
            min_height: None,
            max_height: None,
            border_width: 0.0,
            border_color: Color::TRANSPARENT,
            box_sizing: BoxSizing::default(),
            overflow: Overflow::default(),
            position: Position::default(),
            inset: Spacing::default(),
            inset_specified: Sides::uniform(false),
            margin_auto: Sides::uniform(false),
        }
    }

    /// Applies resolved `min-width`/`max-width` to a used content width.
    #[must_use]
    pub fn clamp_width(&self, width: Px) -> Px {
        let mut width = width.max(0.0);
        if let Some(min) = self.min_width {
            width = width.max(min);
        }
        if let Some(max) = self.max_width {
            width = width.min(max);
        }
        width
    }

    /// Applies resolved `min-height`/`max-height` to a used content
    /// height.
    #[must_use]
    pub fn clamp_height(&self, height: Px) -> Px {
        let mut height = height.max(0.0);
        if let Some(min) = self.min_height {
            height = height.max(min);
        }
        if let Some(max) = self.max_height {
            height = height.min(max);
        }
        height
    }
}

/// Initial (root) font size in CSS pixels.
const INITIAL_FONT_SIZE: Px = 16.0;

/// The minimal user-agent stylesheet: gives `body` the browser-standard
/// 8px margin, hides non-rendered elements, and applies the standard
/// inline defaults to the inline elements the engine recognizes,
/// exercising the user-agent cascade origin.
const USER_AGENT_STYLESHEET: &str = "body { margin: 8px; } \
     head, title, style, script, meta, link { display: none; } \
     span, a, em, strong, b, i, u, small, sub, sup, code, q { display: inline; }";

/// Computed styles keyed by element node.
///
/// Nodes without an entry (text nodes, document) fall back to the initial
/// style; nearest-ancestor inheritance is applied during [`recalc`].
#[derive(Debug, Clone, Default)]
pub struct StyleTree {
    styles: HashMap<NodeId, ComputedStyle>,
}

impl StyleTree {
    /// The computed style for an element node, or the initial style when
    /// the node has none.
    #[must_use]
    pub fn get(&self, node: NodeId) -> &ComputedStyle {
        static INITIAL: std::sync::OnceLock<ComputedStyle> = std::sync::OnceLock::new();
        let initial = INITIAL.get_or_init(ComputedStyle::initial);
        self.styles.get(&node).unwrap_or(initial)
    }

    /// Whether `node` has a computed style entry.
    #[must_use]
    pub fn contains(&self, node: NodeId) -> bool {
        self.styles.contains_key(&node)
    }

    fn insert(&mut self, node: NodeId, style: ComputedStyle) {
        self.styles.insert(node, style);
    }
}

/// One cascadeable declaration with its cascade keys.
struct CascadeEntry<'d> {
    /// The combined origin+importance rank per CSS Cascading Level 4's
    /// cascade sort (see `build_cascade`).
    rank: u8,
    /// Specificity of the selector this declaration came from.
    specificity: rustium_css::Specificity,
    /// Source order (later wins among equal keys).
    order: u32,
    selector: &'d Selector,
    declaration: &'d rustium_css::Declaration,
}

/// Cascade sort ranks over the implemented origins, per CSS Cascading
/// Level 4's cascade sort (descending precedence): important user-agent
/// (rank 1), important author (3), normal author (2), normal user-agent
/// (0). `build_cascade` receives the base rank of an origin (0 for UA,
/// 2 for author) and adds 1 for important declarations. The user origin
/// does not exist yet.
const NORMAL_UA: u8 = 0;
const NORMAL_AUTHOR: u8 = 2;

/// Builds the sorted cascade list for a set of stylesheets.
///
/// One entry per (selector, declaration) pair: a rule with several
/// selectors contributes its declarations once per selector, each with
/// that selector's specificity. Applying the same declaration twice is
/// idempotent, and sorting (rank, specificity, order) reproduces the
/// cascade's winner.
fn build_cascade<'d>(
    sheets: &'d [Stylesheet],
    normal_rank: u8,
    base_order: &mut u32,
) -> Vec<CascadeEntry<'d>> {
    let mut entries = Vec::new();
    for sheet in sheets {
        for rule in &sheet.rules {
            for selector in &rule.selectors {
                let specificity = rustium_css::specificity(selector);
                for declaration in &rule.declarations {
                    let rank = if declaration.important {
                        normal_rank + 1
                    } else {
                        normal_rank
                    };
                    entries.push(CascadeEntry {
                        rank,
                        specificity,
                        order: *base_order,
                        selector,
                        declaration,
                    });
                    *base_order += 1;
                }
            }
        }
    }
    entries.sort_by_key(|entry| (entry.rank, entry.specificity, entry.order));
    entries
}

/// Containing-block dimensions used to resolve percentage lengths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolveContext {
    /// Width of the containing block in CSS pixels.
    pub containing_width: f32,
    /// Height of the containing block in CSS pixels.
    pub containing_height: f32,
}

impl Default for ResolveContext {
    fn default() -> Self {
        Self {
            containing_width: 800.0,
            containing_height: 600.0,
        }
    }
}

/// Computes styles for the whole document with default dimensions.
#[must_use]
pub fn recalc(tree: &Tree, stylesheets: &[Stylesheet]) -> StyleTree {
    recalc_with_context(tree, stylesheets, ResolveContext::default())
}

/// Computes styles for the whole document using `context` to resolve
/// percentages. Callers with a known viewport should pass it here.
///
/// Walks the tree from the document root in document order, applying the
/// cascade for each element and inheriting from the parent element's
/// computed style.
#[must_use]
pub fn recalc_with_context(
    tree: &Tree,
    stylesheets: &[Stylesheet],
    context: ResolveContext,
) -> StyleTree {
    let ua_sheet = rustium_css::parse(USER_AGENT_STYLESHEET);
    let ua_sheets = std::slice::from_ref(&ua_sheet);
    let mut order = 0;
    let mut cascade = build_cascade(ua_sheets, NORMAL_UA, &mut order);
    cascade.extend(build_cascade(stylesheets, NORMAL_AUTHOR, &mut order));
    // build_cascade sorts its own slice; the concatenation must be sorted
    // once more to interleave the origins correctly.
    cascade.sort_by_key(|entry| (entry.rank, entry.specificity, entry.order));

    let mut style_tree = StyleTree::default();
    let root_style = ComputedStyle::initial();
    // Walk elements in document order (pre-order), carrying the inherited
    // style of the nearest element ancestor.
    for node in tree.descendants(tree.document()) {
        if !tree.is_element(node) {
            continue;
        }
        let parent_style = nearest_element_ancestor_style(tree, &style_tree, node, &root_style);
        let mut declared = DeclaredValues::default();
        for entry in &cascade {
            if selector_matches(tree, node, entry.selector) {
                apply_declaration(&mut declared, entry.declaration);
            }
        }
        // Inline declarations are applied last: they win over normal
        // author rules and are parsed with the same fail-soft value
        // subset as stylesheets.
        if let Some(inline) = tree.attribute(node, "style") {
            for declaration in rustium_css::parse_declarations(inline) {
                apply_declaration(&mut declared, &declaration);
            }
        }
        style_tree.insert(node, resolve(declared, &parent_style, context));
    }
    style_tree
}

/// The style of the nearest element ancestor (for inheritance).
fn nearest_element_ancestor_style(
    tree: &Tree,
    style_tree: &StyleTree,
    node: NodeId,
    root_style: &ComputedStyle,
) -> ComputedStyle {
    let mut current = node;
    while let Some(parent) = tree.parent(current) {
        if tree.is_element(parent) {
            return style_tree
                .styles
                .get(&parent)
                .cloned()
                .unwrap_or_else(|| root_style.clone());
        }
        current = parent;
    }
    root_style.clone()
}

fn declared_length(value: &Value) -> Option<Length> {
    match value {
        Value::Length(px) => Some(Length::px(*px)),
        Value::RelativeLength(length) => Some(*length),
        _ => None,
    }
}

fn declared_sides(value: &Value) -> Option<Sides<Length>> {
    match value {
        Value::Box(sides) => Some(Sides {
            top: Length::px(sides.top),
            right: Length::px(sides.right),
            bottom: Length::px(sides.bottom),
            left: Length::px(sides.left),
        }),
        Value::RelativeSides(sides) => Some(*sides),
        _ => None,
    }
}

/// Applies one declaration (later applications win).
#[allow(clippy::too_many_lines)]
fn apply_declaration(declared: &mut DeclaredValues, declaration: &rustium_css::Declaration) {
    match (declaration.property.as_str(), &declaration.value) {
        ("color", Value::Color(color)) => declared.color = Some(*color),
        ("background-color", Value::Color(color)) => declared.background_color = Some(*color),
        ("font-size", _) => declared.font_size = declared_length(&declaration.value),
        ("gap", _) => declared.gap = declared_length(&declaration.value),
        ("width", _) => declared.width = declared_length(&declaration.value),
        ("height", _) => declared.height = declared_length(&declaration.value),
        ("min-width", _) => declared.min_width = declared_length(&declaration.value),
        ("max-width", _) => declared.max_width = declared_length(&declaration.value),
        ("min-height", _) => declared.min_height = declared_length(&declaration.value),
        ("max-height", _) => declared.max_height = declared_length(&declaration.value),
        ("border-width", _) => declared.border_width = declared_length(&declaration.value),
        ("border-color", Value::Color(color)) => declared.border_color = Some(*color),
        ("position", Value::Ident(ident)) => {
            declared.position = Some(match ident.as_str() {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                _ => Position::Static,
            });
        }
        ("top" | "right" | "bottom" | "left", _) => {
            if let Some(length) = declared_length(&declaration.value) {
                let inset = declared
                    .inset
                    .get_or_insert_with(|| Sides::uniform(Length::px(0.0)));
                match declaration.property.as_str() {
                    "top" => {
                        inset.top = length;
                        declared.inset_specified.top = true;
                    }
                    "right" => {
                        inset.right = length;
                        declared.inset_specified.right = true;
                    }
                    "bottom" => {
                        inset.bottom = length;
                        declared.inset_specified.bottom = true;
                    }
                    _ => {
                        inset.left = length;
                        declared.inset_specified.left = true;
                    }
                }
            }
        }
        ("overflow", Value::Ident(ident)) => {
            declared.overflow = Some(match ident.as_str() {
                "hidden" => Overflow::Hidden,
                "auto" => Overflow::Auto,
                "scroll" => Overflow::Scroll,
                _ => Overflow::Visible,
            });
        }
        ("box-sizing", Value::Ident(ident)) => {
            declared.box_sizing = Some(match ident.as_str() {
                "border-box" => BoxSizing::BorderBox,
                _ => BoxSizing::ContentBox,
            });
        }
        ("grid-column", Value::Integer(span)) => declared.column_span = Some((*span).max(1)),
        ("grid-row", Value::Integer(span)) => declared.row_span = Some((*span).max(1)),
        ("margin", Value::MarginAuto(sides)) => declared.margin_auto = Some(*sides),
        (
            "margin-top" | "margin-right" | "margin-bottom" | "margin-left",
            Value::MarginAuto(sides),
        ) => {
            let auto = declared
                .margin_auto
                .get_or_insert_with(|| Sides::uniform(false));
            auto.top |= sides.top;
            auto.right |= sides.right;
            auto.bottom |= sides.bottom;
            auto.left |= sides.left;
        }
        ("margin", _) => declared.margin = declared_sides(&declaration.value),
        ("padding", _) => declared.padding = declared_sides(&declaration.value),
        ("display", Value::Ident(ident)) => {
            declared.display = Some(match ident.as_str() {
                "none" => Display::None,
                "inline" | "inline-block" => Display::Inline,
                "flex" => Display::Flex,
                "grid" => Display::Grid,
                // Documented simplification: every other display value
                // the parser accepts behaves as block.
                _ => Display::Block,
            });
        }
        ("flex-direction", Value::Ident(ident)) => {
            declared.flex_direction = Some(match ident.as_str() {
                "column" => FlexDirection::Column,
                _ => FlexDirection::Row,
            });
        }
        ("flex-wrap", Value::Ident(ident)) => {
            declared.flex_wrap = Some(if ident == "wrap" {
                FlexWrap::Wrap
            } else {
                FlexWrap::NoWrap
            });
        }
        ("flex-grow", Value::Number(number)) => declared.flex_grow = Some(number.max(0.0)),
        ("flex-shrink", Value::Number(number)) => declared.flex_shrink = Some(number.max(0.0)),
        ("flex-basis", _) => declared.flex_basis = declared_length(&declaration.value),
        ("justify-content", Value::Ident(ident)) => {
            declared.justify_content = Some(match ident.as_str() {
                "center" => JustifyContent::Center,
                "flex-end" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                _ => JustifyContent::FlexStart,
            });
        }
        ("align-items", Value::Ident(ident)) => {
            declared.align_items = Some(match ident.as_str() {
                "flex-start" => AlignItems::FlexStart,
                "center" => AlignItems::Center,
                "flex-end" => AlignItems::FlexEnd,
                _ => AlignItems::Stretch,
            });
        }
        ("grid-template-columns", Value::Ident(ident)) => {
            declared.grid_columns = Some(parse_grid_columns(ident));
        }
        ("grid-template-areas", Value::GridAreas(rows)) => {
            declared.grid_areas = Some(GridAreas::new(rows.clone()));
        }
        ("grid-area", Value::Ident(ident)) => {
            declared.grid_area = Some(ident.clone());
        }
        ("grid-auto-flow", Value::Ident(ident)) => {
            declared.grid_auto_flow = Some(if ident.contains("dense") {
                GridAutoFlow::Dense
            } else {
                GridAutoFlow::Row
            });
        }
        _ => {} // Unknown properties are ignored.
    }
}

/// Whether a complex selector matches an element (the rightmost compound
/// is the subject).
#[must_use]
pub fn selector_matches(tree: &Tree, node: NodeId, selector: &Selector) -> bool {
    let Some(last) = selector.compounds.len().checked_sub(1) else {
        return false;
    };
    matches_compound_at(tree, node, selector, last)
}

/// Matches `selector.compounds[index]` against `node` and then walks the
/// remaining combinators leftwards.
fn matches_compound_at(tree: &Tree, node: NodeId, selector: &Selector, index: usize) -> bool {
    if !matches_compound(tree, node, &selector.compounds[index]) {
        return false;
    }
    if index == 0 {
        return true;
    }
    let combinator = selector.combinators[index - 1];
    let previous = index - 1;
    match combinator {
        Combinator::Child => tree
            .parent(node)
            .filter(|&parent| tree.is_element(parent))
            .is_some_and(|parent| matches_compound_at(tree, parent, selector, previous)),
        Combinator::Descendant => element_ancestors(tree, node)
            .iter()
            .any(|&ancestor| matches_compound_at(tree, ancestor, selector, previous)),
        Combinator::NextSibling => previous_element_sibling(tree, node)
            .is_some_and(|sibling| matches_compound_at(tree, sibling, selector, previous)),
        Combinator::SubsequentSibling => preceding_element_siblings(tree, node)
            .iter()
            .any(|&sibling| matches_compound_at(tree, sibling, selector, previous)),
    }
}

/// The element ancestors of `node` (nearest first; the document node is
/// not an element and is excluded).
fn element_ancestors(tree: &Tree, node: NodeId) -> Vec<NodeId> {
    let mut ancestors = Vec::new();
    let mut current = node;
    while let Some(parent) = tree.parent(current) {
        if tree.is_element(parent) {
            ancestors.push(parent);
        }
        current = parent;
    }
    ancestors
}

/// The immediately preceding element sibling of `node`, if any.
fn previous_element_sibling(tree: &Tree, node: NodeId) -> Option<NodeId> {
    preceding_element_siblings(tree, node).first().copied()
}

/// All preceding element siblings of `node`, nearest first.
fn preceding_element_siblings(tree: &Tree, node: NodeId) -> Vec<NodeId> {
    let mut siblings = Vec::new();
    if let Some(parent) = tree.parent(node) {
        for &child in tree.children(parent) {
            if child == node {
                break;
            }
            if tree.is_element(child) {
                siblings.push(child);
            }
        }
        siblings.reverse();
    }
    siblings
}

/// Whether a compound selector matches an element.
fn matches_compound(tree: &Tree, node: NodeId, compound: &CompoundSelector) -> bool {
    compound
        .components
        .iter()
        .all(|component| matches_simple(tree, node, component))
}

/// Whether one simple selector component matches an element.
fn matches_simple(tree: &Tree, node: NodeId, component: &SimpleSelector) -> bool {
    match component {
        SimpleSelector::Universal => true,
        SimpleSelector::Tag(tag) => tree
            .element(node)
            .is_some_and(|element| element.local_name.eq_ignore_ascii_case(tag)),
        SimpleSelector::Class(class) => tree.has_class(node, class),
        SimpleSelector::Id(id) => tree.attribute(node, "id") == Some(id.as_str()),
        SimpleSelector::Attribute { name, matcher } => matches_attribute(tree, node, name, matcher),
        SimpleSelector::Pseudo(pseudo) => matches_pseudo(tree, node, pseudo),
    }
}

/// Whether an attribute selector matches an element.
fn matches_attribute(tree: &Tree, node: NodeId, name: &str, matcher: &AttributeMatcher) -> bool {
    let value = tree.attribute(node, name);
    match matcher {
        AttributeMatcher::Exists => value.is_some(),
        AttributeMatcher::Equals(expected) => value == Some(expected.as_str()),
        AttributeMatcher::Includes(word) => {
            value.is_some_and(|value| value.split_ascii_whitespace().any(|token| token == word))
        }
        AttributeMatcher::DashMatch(prefix) => value.is_some_and(|value| {
            value == prefix.as_str() || value.starts_with(format!("{prefix}-").as_str())
        }),
        // Per Selectors: an empty string never matches with `^=`, `$=`
        // or `*=`.
        AttributeMatcher::Prefix(prefix) => {
            !prefix.is_empty() && value.is_some_and(|value| value.starts_with(prefix.as_str()))
        }
        AttributeMatcher::Suffix(suffix) => {
            !suffix.is_empty() && value.is_some_and(|value| value.ends_with(suffix.as_str()))
        }
        AttributeMatcher::Substring(part) => {
            !part.is_empty() && value.is_some_and(|value| value.contains(part.as_str()))
        }
    }
}

/// Whether a pseudo-class matches an element.
fn matches_pseudo(tree: &Tree, node: NodeId, pseudo: &PseudoClass) -> bool {
    match pseudo {
        PseudoClass::FirstChild => is_nth_child(tree, node, false),
        PseudoClass::LastChild => is_nth_child(tree, node, true),
        PseudoClass::Root => tree
            .parent(node)
            .is_some_and(|parent| matches!(tree.kind(parent), NodeKind::Document)),
        PseudoClass::Empty => !tree
            .children(node)
            .iter()
            .any(|&child| matches!(tree.kind(child), NodeKind::Element(_) | NodeKind::Text(_))),
        PseudoClass::Not(compounds) => !compounds
            .iter()
            .any(|compound| matches_compound(tree, node, compound)),
    }
}

/// Whether `node` is the first (`from_start`) or last element child of
/// its parent.
fn is_nth_child(tree: &Tree, node: NodeId, from_start: bool) -> bool {
    let Some(parent) = tree.parent(node) else {
        return false; // Detached elements match neither.
    };
    let mut elements = tree
        .children(parent)
        .iter()
        .copied()
        .filter(|&child| tree.is_element(child));
    let Some(first_or_last) = (if from_start {
        elements.next_back()
    } else {
        elements.next()
    }) else {
        return false;
    };
    first_or_last == node
}

/// Parses the Phase 9 grid subset: `repeat(N, 1fr)` or N × `1fr`.
/// Anything else is a single column (fail-soft, documented).
fn parse_grid_columns(text: &str) -> GridColumns {
    let text = text.trim().to_ascii_lowercase();
    if let Some(rest) = text.strip_prefix("repeat(")
        && rest.contains("1fr")
        && let Some(count) = rest
            .split([',', ')'])
            .next()
            .and_then(|value| value.trim().parse::<u32>().ok())
    {
        return GridColumns::new(count);
    }
    let count = text
        .split_whitespace()
        .filter(|token| *token == "1fr")
        .count();
    GridColumns::new(u32::try_from(count).unwrap_or(u32::MAX))
}

/// Resolves declared values into a [`ComputedStyle`] by applying
/// inheritance and initial values.
fn resolve(
    declared: DeclaredValues,
    parent: &ComputedStyle,
    context: ResolveContext,
) -> ComputedStyle {
    let font_size = declared.font_size.map_or(parent.font_size, |length| {
        length.resolve(parent.font_size, INITIAL_FONT_SIZE, parent.font_size)
    });
    let resolve_width = |length: Option<Length>| {
        length.map(|length| length.resolve(font_size, INITIAL_FONT_SIZE, context.containing_width))
    };
    let resolve_height = |length: Option<Length>| {
        length.map(|length| length.resolve(font_size, INITIAL_FONT_SIZE, context.containing_height))
    };
    let resolve_sides = |sides: Option<Sides<Length>>| {
        sides.map(|sides| Spacing {
            top: sides
                .top
                .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
            right: sides
                .right
                .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
            bottom: sides
                .bottom
                .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
            left: sides
                .left
                .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
        })
    };
    ComputedStyle {
        color: declared.color.unwrap_or(parent.color),
        background_color: declared.background_color.unwrap_or(Color::TRANSPARENT),
        font_size,
        margin: resolve_sides(declared.margin).unwrap_or_default(),
        padding: resolve_sides(declared.padding).unwrap_or_default(),
        display: declared.display.unwrap_or_default(),
        flex_direction: declared.flex_direction.unwrap_or_default(),
        flex_wrap: declared.flex_wrap.unwrap_or_default(),
        flex_grow: declared.flex_grow.unwrap_or(0.0),
        flex_shrink: declared.flex_shrink.unwrap_or(1.0),
        flex_basis: resolve_width(declared.flex_basis),
        justify_content: declared.justify_content.unwrap_or_default(),
        align_items: declared.align_items.unwrap_or_default(),
        grid_columns: declared.grid_columns.unwrap_or_default(),
        grid_areas: declared.grid_areas,
        grid_area: declared.grid_area,
        grid_auto_flow: declared.grid_auto_flow.unwrap_or_default(),
        gap: resolve_width(declared.gap).unwrap_or(0.0),
        column_span: declared.column_span.unwrap_or(1),
        row_span: declared.row_span.unwrap_or(1),
        width: resolve_width(declared.width),
        height: resolve_height(declared.height),
        min_width: resolve_width(declared.min_width),
        max_width: resolve_width(declared.max_width),
        min_height: resolve_height(declared.min_height),
        max_height: resolve_height(declared.max_height),
        border_width: resolve_width(declared.border_width).unwrap_or(0.0),
        border_color: declared.border_color.unwrap_or(Color::TRANSPARENT),
        box_sizing: declared.box_sizing.unwrap_or_default(),
        overflow: declared.overflow.unwrap_or_default(),
        position: declared.position.unwrap_or_default(),
        inset: declared
            .inset
            .map_or_else(Spacing::default, |sides| Spacing {
                top: sides
                    .top
                    .resolve(font_size, INITIAL_FONT_SIZE, context.containing_height),
                right: sides
                    .right
                    .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
                bottom: sides.bottom.resolve(
                    font_size,
                    INITIAL_FONT_SIZE,
                    context.containing_height,
                ),
                left: sides
                    .left
                    .resolve(font_size, INITIAL_FONT_SIZE, context.containing_width),
            }),
        inset_specified: declared.inset_specified,
        margin_auto: declared
            .margin_auto
            .unwrap_or_else(|| Sides::uniform(false)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustium_css::parse as parse_css;

    fn html_with_body_and_children() -> (Tree, NodeId, NodeId) {
        let mut tree = Tree::new();
        let html = tree.create_element("html", Vec::new());
        let body = tree.create_element("body", Vec::new());
        tree.append(tree.document(), html);
        tree.append(html, body);
        (tree, html, body)
    }

    fn element(
        tree: &mut Tree,
        parent: NodeId,
        tag: &str,
        attrs: Vec<rustium_dom::Attribute>,
    ) -> NodeId {
        let node = tree.create_element(tag, attrs);
        tree.append(parent, node);
        node
    }

    fn class(value: &str) -> rustium_dom::Attribute {
        rustium_dom::Attribute {
            prefix: None,
            name: "class".into(),
            value: value.into(),
        }
    }

    #[test]
    fn absolute_position_declaration_flags_are_resolved() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let box_node = element(&mut tree, body, "div", vec![class("box")]);
        let sheet =
            parse_css(".box { position: absolute; left: 10px; margin: auto; width: 20px; }");
        let styles = recalc(&tree, &[sheet]);
        let style = styles.get(box_node);
        assert_eq!(style.position, Position::Absolute);
        assert!(style.inset_specified.left);
        assert!(!style.inset_specified.right);
        assert!(style.margin_auto.left && style.margin_auto.right);
    }

    #[test]
    fn relative_position_offsets_are_resolved() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let box_node = element(&mut tree, body, "div", vec![class("box")]);
        let sheet = parse_css(".box { position: relative; top: 10px; left: 25%; }");
        let styles = recalc_with_context(
            &tree,
            &[sheet],
            ResolveContext {
                containing_width: 200.0,
                containing_height: 100.0,
            },
        );
        let style = styles.get(box_node);
        assert_eq!(style.position, Position::Relative);
        assert_eq!(style.inset.top, 10.0);
        assert_eq!(style.inset.left, 50.0);
    }

    #[test]
    fn grid_areas_and_dense_flow_are_resolved() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let grid = element(&mut tree, body, "div", vec![class("grid")]);
        let item = element(&mut tree, grid, "div", vec![class("item")]);
        let sheet = parse_css(
            ".grid { display: grid; grid-template-areas: \"a a\" \"b b\"; \
             grid-auto-flow: dense; } .item { grid-area: b; }",
        );
        let styles = recalc(&tree, &[sheet]);
        let grid_style = styles.get(grid);
        let areas = grid_style.grid_areas.as_ref().expect("areas");
        assert_eq!(areas.columns(), 2);
        assert_eq!(areas.bounds("b"), Some((1, 0, 1, 2)));
        assert_eq!(grid_style.grid_auto_flow, GridAutoFlow::Dense);
        assert_eq!(styles.get(item).grid_area.as_deref(), Some("b"));
    }

    #[test]
    fn overflow_is_resolved() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let box_node = element(&mut tree, body, "div", vec![class("box")]);
        let sheet = parse_css(".box { overflow: hidden; }");
        let styles = recalc(&tree, &[sheet]);
        assert_eq!(styles.get(box_node).overflow, Overflow::Hidden);
    }

    #[test]
    fn flex_grow_shrink_basis_and_wrap_are_resolved() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let row = element(&mut tree, body, "div", vec![class("row")]);
        let sheet = parse_css(
            ".row { display: flex; flex-wrap: wrap; flex-grow: 2; \
             flex-shrink: 0; flex-basis: 20%; }",
        );
        let styles = recalc_with_context(
            &tree,
            &[sheet],
            ResolveContext {
                containing_width: 200.0,
                containing_height: 100.0,
            },
        );
        let style = styles.get(row);
        assert_eq!(style.flex_wrap, FlexWrap::Wrap);
        assert_eq!(style.flex_grow, 2.0);
        assert_eq!(style.flex_shrink, 0.0);
        assert_eq!(style.flex_basis, Some(40.0));
    }

    #[test]
    fn relative_lengths_resolve_against_context() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let p = element(&mut tree, body, "p", Vec::new());
        let sheet = parse_css(
            "p { font-size: 2em; width: 50%; height: 25%; margin: 1em; \
             padding: 2%; min-width: 30%; max-height: 10%; }",
        );
        let styles = recalc_with_context(
            &tree,
            &[sheet],
            ResolveContext {
                containing_width: 200.0,
                containing_height: 100.0,
            },
        );
        let style = styles.get(p);
        assert_eq!(style.font_size, 32.0);
        assert_eq!(style.width, Some(100.0));
        assert_eq!(style.height, Some(25.0));
        assert_eq!(style.margin.left, 32.0);
        assert_eq!(style.padding.top, 4.0);
        assert_eq!(style.min_width, Some(60.0));
        assert_eq!(style.max_height, Some(10.0));
    }

    #[test]
    fn selector_matching() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let div = element(
            &mut tree,
            body,
            "div",
            vec![class("note highlighted"), id("main")],
        );

        let tag = Selector::compound(vec![SimpleSelector::Tag("div".into())]);
        let class_sel = Selector::compound(vec![SimpleSelector::Class("highlighted".into())]);
        let id_sel = Selector::compound(vec![SimpleSelector::Id("main".into())]);
        let miss = Selector::compound(vec![SimpleSelector::Class("nope".into())]);
        let compound = Selector::compound(vec![
            SimpleSelector::Tag("div".into()),
            SimpleSelector::Class("note".into()),
            SimpleSelector::Id("main".into()),
        ]);

        assert!(selector_matches(&tree, div, &tag));
        assert!(selector_matches(&tree, div, &class_sel));
        assert!(selector_matches(&tree, div, &id_sel));
        assert!(!selector_matches(&tree, div, &miss));
        assert!(selector_matches(&tree, div, &compound));
        assert!(!selector_matches(&tree, body, &tag));
    }

    fn id(value: &str) -> rustium_dom::Attribute {
        rustium_dom::Attribute {
            prefix: None,
            name: "id".into(),
            value: value.into(),
        }
    }

    fn href(value: &str) -> rustium_dom::Attribute {
        rustium_dom::Attribute {
            prefix: None,
            name: "href".into(),
            value: value.into(),
        }
    }

    fn parse_selector(text: &str) -> Selector {
        rustium_css::parse_selector(text).expect("valid selector")
    }

    #[test]
    fn combinators_match() {
        let (mut tree, _html, body) = html_with_body_and_children();
        // body > div.outer > p.first + p.second ~ p.third
        let div = element(&mut tree, body, "div", vec![class("outer")]);
        let p1 = element(&mut tree, div, "p", vec![class("first")]);
        let p2 = element(&mut tree, div, "p", vec![class("second")]);
        let p3 = element(&mut tree, div, "p", vec![class("third")]);
        let nested = element(&mut tree, p1, "span", Vec::new());

        assert!(selector_matches(&tree, p2, &parse_selector("div > p")));
        assert!(selector_matches(
            &tree,
            p1,
            &parse_selector("div.outer > p")
        ));
        assert!(!selector_matches(&tree, div, &parse_selector("div > p")));

        assert!(selector_matches(
            &tree,
            nested,
            &parse_selector("body span")
        ));
        assert!(selector_matches(
            &tree,
            nested,
            &parse_selector("div p span")
        ));
        assert!(!selector_matches(
            &tree,
            nested,
            &parse_selector("div > span")
        ));

        assert!(selector_matches(&tree, p2, &parse_selector("p.first + p")));
        assert!(!selector_matches(&tree, p3, &parse_selector("p.first + p")));
        assert!(selector_matches(&tree, p2, &parse_selector("p.first ~ p")));
        assert!(selector_matches(&tree, p3, &parse_selector("p.first ~ p")));
        assert!(!selector_matches(&tree, p1, &parse_selector("p ~ p")));
    }

    #[test]
    fn attribute_selectors_match() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let a = element(
            &mut tree,
            body,
            "a",
            vec![href("https://example.com/doc.pdf")],
        );
        let other = element(&mut tree, body, "a", Vec::new());
        let lang = element(
            &mut tree,
            body,
            "p",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "lang".into(),
                value: "en-US".into(),
            }],
        );

        assert!(selector_matches(&tree, a, &parse_selector("[href]")));
        assert!(!selector_matches(&tree, other, &parse_selector("[href]")));
        assert!(selector_matches(
            &tree,
            a,
            &parse_selector("[href$=\".pdf\"]")
        ));
        assert!(!selector_matches(
            &tree,
            a,
            &parse_selector("[href$=\".PDF\"]")
        ));
        assert!(selector_matches(
            &tree,
            a,
            &parse_selector("[href^=\"https://\"]")
        ));
        assert!(selector_matches(
            &tree,
            a,
            &parse_selector("[href*=\"ample\"]")
        ));
        assert!(!selector_matches(&tree, a, &parse_selector("[href*=\"\"]")));
        assert!(selector_matches(&tree, lang, &parse_selector("[lang|=en]")));
        assert!(selector_matches(
            &tree,
            lang,
            &parse_selector("[lang=en-US]")
        ));
    }

    #[test]
    fn pseudo_classes_match() {
        let (mut tree, html, body) = html_with_body_and_children();
        let p1 = element(&mut tree, body, "p", Vec::new());
        let p2 = element(&mut tree, body, "p", Vec::new());
        // The wrapper lives under html (not body), so p1/p2 remain
        // body's first and last element children.
        let wrapper = element(&mut tree, html, "div", Vec::new());
        let empty = element(&mut tree, wrapper, "div", Vec::new());
        let non_empty = element(&mut tree, wrapper, "div", Vec::new());
        let text = tree.create_text("x");
        tree.append(non_empty, text);

        assert!(selector_matches(&tree, html, &parse_selector(":root")));
        assert!(!selector_matches(&tree, body, &parse_selector(":root")));
        assert!(selector_matches(&tree, html, &parse_selector("html:root")));

        assert!(selector_matches(
            &tree,
            p1,
            &parse_selector("p:first-child")
        ));
        assert!(!selector_matches(
            &tree,
            p2,
            &parse_selector("p:first-child")
        ));
        assert!(selector_matches(&tree, p2, &parse_selector("p:last-child")));
        assert!(!selector_matches(
            &tree,
            p1,
            &parse_selector("p:last-child")
        ));

        assert!(selector_matches(&tree, empty, &parse_selector(":empty")));
        assert!(!selector_matches(
            &tree,
            non_empty,
            &parse_selector(":empty")
        ));

        assert!(selector_matches(
            &tree,
            p2,
            &parse_selector("p:not(:first-child)")
        ));
        assert!(!selector_matches(
            &tree,
            p1,
            &parse_selector("p:not(:first-child)")
        ));
        assert!(selector_matches(
            &tree,
            empty,
            &parse_selector(":not(p, span)")
        ));
        assert!(!selector_matches(
            &tree,
            p1,
            &parse_selector(":not(p, span)")
        ));
    }

    #[test]
    fn cascade_specificity_and_author_over_ua() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let p = element(&mut tree, body, "p", vec![class("a")]);

        // UA sheet gives body margin: 8px; the author sheet overrides with
        // 0 and provides competing rules for p.
        let sheets = vec![parse_css(
            "p { color: blue; margin: 2px; } .a { color: green; } body { margin: 0; }",
        )];
        let styles = recalc(&tree, &sheets);

        let style = styles.get(p);
        // .a beats p by specificity.
        assert_eq!(
            style.color,
            Color {
                r: 0,
                g: 128,
                b: 0,
                a: 255
            }
        );
        // The losing declaration does not override the winner even though
        // it comes later in source order.
        assert_eq!(style.margin.top, 2.0);
        // Author body{margin:0} overrides the UA body{margin:8px}.
        assert_eq!(styles.get(body).margin.top, 0.0);
    }

    #[test]
    fn important_beats_specificity_and_origin() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let p = element(&mut tree, body, "p", vec![id("main")]);

        // An important author declaration beats a higher-specificity
        // normal one; a later normal declaration cannot overturn it.
        let sheets = vec![parse_css(
            "#main { color: blue; } p { color: red !important; } .later { color: yellow; } p.important-try { color: purple; }",
        )];
        let styles = recalc(&tree, &sheets);
        assert_eq!(
            styles.get(p).color,
            Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            }
        );

        // Per CSS Cascading: important UA beats important author; normal
        // author beats normal UA.
        let sheets = vec![parse_css("body { margin: 0 !important; }")];
        let styles = recalc(&tree, &sheets);
        // UA body{margin:8px} is not important, author important wins.
        assert_eq!(styles.get(body).margin.top, 0.0);
    }

    #[test]
    fn source_order_breaks_ties() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let p = element(&mut tree, body, "p", Vec::new());
        let sheets = vec![parse_css("p { color: blue; } p { color: green; }")];
        let styles = recalc(&tree, &sheets);
        assert_eq!(
            styles.get(p).color,
            Color {
                r: 0,
                g: 128,
                b: 0,
                a: 255
            }
        );
    }

    #[test]
    fn inheritance_of_color_and_font_size() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let p = element(&mut tree, body, "p", Vec::new());
        let span = element(&mut tree, body, "span", Vec::new());
        tree.append_text(p, "text");

        let sheets = vec![parse_css("body { color: purple; font-size: 24px; }")];
        let styles = recalc(&tree, &sheets);

        assert_eq!(styles.get(body).font_size, 24.0);
        // Children inherit color/font-size even without matching rules.
        assert_eq!(styles.get(p).color, styles.get(body).color);
        assert_eq!(styles.get(span).font_size, 24.0);
        // Backgrounds do not inherit.
        assert_eq!(styles.get(p).background_color, Color::TRANSPARENT);
    }

    #[test]
    fn grid_spans_are_resolved() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "class".to_owned(),
                value: "g".to_owned(),
            }],
        );
        tree.append(tree.document(), node);
        let sheets = vec![parse_css(".g { grid-column: span 2; grid-row: span 3; }")];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(node).column_span, 2);
        assert_eq!(styles.get(node).row_span, 3);
    }

    #[test]
    fn box_model_properties_are_resolved() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "class".to_owned(),
                value: "box".to_owned(),
            }],
        );
        tree.append(tree.document(), node);
        let sheets = vec![parse_css(
            ".box { width: 40px; height: 12px; border-width: 2px; \
             border-color: #123456; box-sizing: border-box; }",
        )];
        let styles = recalc(&tree, &sheets);
        let style = styles.get(node);
        assert_eq!(style.width, Some(40.0));
        assert_eq!(style.height, Some(12.0));
        assert_eq!(style.border_width, 2.0);
        assert_eq!(
            style.border_color,
            rustium_css::parse_color("#123456").expect("valid color")
        );
        assert_eq!(style.box_sizing, BoxSizing::BorderBox);
    }

    #[test]
    fn gap_is_resolved_as_a_length() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "class".to_owned(),
                value: "g".to_owned(),
            }],
        );
        tree.append(tree.document(), node);
        let sheets = vec![parse_css(".g { gap: 8px; }")];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(node).gap, 8.0);
    }

    #[test]
    fn grid_columns_are_resolved() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "class".to_owned(),
                value: "g".to_owned(),
            }],
        );
        tree.append(tree.document(), node);
        let sheets = vec![parse_css(
            ".g { display: grid; grid-template-columns: repeat(3, 1fr); }",
        )];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(node).display, Display::Grid);
        assert_eq!(styles.get(node).grid_columns.columns(), 3);
    }

    #[test]
    fn flex_properties_are_resolved() {
        let mut tree = Tree::new();
        let node = tree.create_element(
            "div",
            vec![rustium_dom::Attribute {
                prefix: None,
                name: "class".to_owned(),
                value: "f".to_owned(),
            }],
        );
        tree.append(tree.document(), node);
        let sheets = vec![parse_css(
            ".f { display: flex; flex-direction: column; \
             justify-content: space-between; align-items: center; }",
        )];
        let styles = recalc(&tree, &sheets);
        let style = styles.get(node);
        assert_eq!(style.display, Display::Flex);
        assert_eq!(style.flex_direction, FlexDirection::Column);
        assert_eq!(style.justify_content, JustifyContent::SpaceBetween);
        assert_eq!(style.align_items, AlignItems::Center);
    }

    #[test]
    fn display_none_and_defaults() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let hidden = element(&mut tree, body, "div", vec![class("gone")]);
        let sheets = vec![parse_css(".gone { display: none; }")];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(hidden).display, Display::None);
        assert_eq!(styles.get(body).display, Display::Block);
        assert_eq!(styles.get(body).padding.left, 0.0);
    }

    #[test]
    fn display_inline_parsed_and_defaulted() {
        let (mut tree, _html, body) = html_with_body_and_children();
        let inline = element(&mut tree, body, "div", vec![class("inline")]);
        let blocks = element(&mut tree, body, "div", vec![class("blocks")]);
        let sheets = vec![parse_css(
            ".inline { display: inline; } .blocks { display: block; }",
        )];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(inline).display, Display::Inline);
        assert_eq!(styles.get(blocks).display, Display::Block);
    }

    #[test]
    fn user_agent_inline_defaults() {
        // The UA stylesheet marks the standard inline elements inline;
        // author rules override it by cascade rank.
        let (mut tree, _html, body) = html_with_body_and_children();
        let em = element(&mut tree, body, "em", Vec::new());
        let a = element(&mut tree, body, "a", Vec::new());
        let div = element(&mut tree, body, "div", Vec::new());
        let overridden = element(&mut tree, body, "em", vec![class("block")]);
        let sheets = vec![parse_css(".block { display: block; }")];
        let styles = recalc(&tree, &sheets);
        assert_eq!(styles.get(em).display, Display::Inline);
        assert_eq!(styles.get(a).display, Display::Inline);
        assert_eq!(styles.get(div).display, Display::Block);
        assert_eq!(styles.get(overridden).display, Display::Block);
    }
}

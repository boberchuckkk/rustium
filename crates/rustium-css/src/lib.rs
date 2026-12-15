//! `rustium-css` — CSS parsing and syntax.
//!
//! This crate turns CSS text into structured stylesheets: parsing rules,
//! declarations and selectors, and the syntax primitives the style engine
//! consumes.
//!
//! **Owns**
//! - Stylesheet and rule representations, selector parsing (complex
//!   selectors: compounds joined by descendant/child/sibling
//!   combinators, attribute selectors, pseudo-classes as data), typed
//!   value parsing for the implemented property subset, `!important`
//!   flags, and the cascade input structures ([`Specificity`]).
//!
//! **Non-goals**
//! - Selector matching against the DOM (that is `rustium-style`).
//! - Computed values, inheritance or the cascade itself.
//!
//! Phase 3 status: the selector grammar covers the Selectors Level 3/4
//! core the engine supports — compounds (`tag`, `.class`, `#id`, `*`,
//! `[attr…]`, `:pseudo`), all four combinators (descendant, `>`, `+`,
//! `~`) and specificity per spec (ids / classes+attributes+pseudo-
//! classes / tags). `:not()` accepts a selector list of compounds; other
//! functional pseudo-classes and pseudo-elements parse as invalid (the
//! rule is skipped and counted). The value grammar stays deliberately
//! small (the Phase 1 property set); the `cssparser` evaluation outcome
//! for the value grammar is recorded in ADR-0008.
//!
//! Invalid rules and declarations are skipped and counted
//! ([`Stylesheet::ignored_rules`], [`Stylesheet::ignored_declarations`]).

/// Version of the `rustium-css` crate (equal to the workspace version).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// An RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    /// Red channel (0–255).
    pub r: u8,
    /// Green channel (0–255).
    pub g: u8,
    /// Blue channel (0–255).
    pub b: u8,
    /// Alpha channel (0 = fully transparent, 255 = opaque).
    pub a: u8,
}

impl Color {
    /// Fully transparent color (the initial `background-color`).
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    /// Opaque black (the initial `color`).
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
}

/// A length in CSS pixels.
pub type Px = f32;

/// Unit of a declared length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthUnit {
    /// Absolute CSS pixels.
    Px,
    /// Percentage of the containing block dimension.
    Percent,
    /// Multiple of the element's parent font size.
    Em,
    /// Multiple of the root font size.
    Rem,
}

/// A declared length before computed-value resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Length {
    /// Numeric component (`12` for `12px` or `50` for `50%`).
    pub value: f32,
    /// Unit of the numeric component.
    pub unit: LengthUnit,
}

impl Length {
    /// Absolute pixel length.
    #[must_use]
    pub const fn px(value: f32) -> Self {
        Self {
            value,
            unit: LengthUnit::Px,
        }
    }

    /// Resolves the length to CSS pixels.
    ///
    /// Percentages use `containing`; `em` uses `font_size`, and `rem`
    /// uses `root_font_size`. Negative values are clamped to zero.
    #[must_use]
    pub fn resolve(self, font_size: f32, root_font_size: f32, containing: f32) -> f32 {
        let value = match self.unit {
            LengthUnit::Px => self.value,
            LengthUnit::Percent => self.value * containing / 100.0,
            LengthUnit::Em => self.value * font_size,
            LengthUnit::Rem => self.value * root_font_size,
        };
        value.max(0.0)
    }
}

/// Typed declaration values supported by the implemented property set.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// A color (`color`, `background-color`).
    Color(Color),
    /// A length in pixels.
    Length(Px),
    /// A length whose unit resolves during the style stage.
    RelativeLength(Length),
    /// Per-side relative lengths (`margin`/`padding`).
    RelativeSides(Sides<Length>),
    /// An integer (grid spans in Phase 9).
    Integer(u32),
    /// A non-negative number (`flex-grow`/`flex-shrink`).
    Number(f32),
    /// Rows of named grid areas from `grid-template-areas`.
    GridAreas(Vec<Vec<String>>),
    /// Per-side lengths (resolved `margin`/`padding` shorthand).
    Box(Sides<Px>),
    /// Per-side `auto` margins. Only the all-sides `margin: auto`
    /// shorthand and the four individual `margin-*` properties are
    /// accepted; mixed `auto`/length shorthands fail soft (ADR-0047).
    MarginAuto(Sides<bool>),
    /// Any other identifier (`display` keywords and, later, more).
    Ident(String),
}

/// Four-sided values in CSS order: top, right, bottom, left.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sides<T> {
    /// Top side.
    pub top: T,
    /// Right side.
    pub right: T,
    /// Bottom side.
    pub bottom: T,
    /// Left side.
    pub left: T,
}

impl<T: Copy> Sides<T> {
    /// A box with the same value on all four sides.
    #[must_use]
    pub const fn uniform(value: T) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    /// A box from the CSS 2-value shorthand: vertical, horizontal.
    #[must_use]
    pub const fn from_vertical_horizontal(vertical: T, horizontal: T) -> Self {
        Self {
            top: vertical,
            right: horizontal,
            bottom: vertical,
            left: horizontal,
        }
    }
}

/// The match operation of an attribute selector (`[attr …]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeMatcher {
    /// `[attr]` — the attribute is present.
    Exists,
    /// `[attr="value"]` — exact match.
    Equals(String),
    /// `[attr~="value"]` — whitespace-separated word match.
    Includes(String),
    /// `[attr|="value"]` — equal to value or starting with `value-`.
    DashMatch(String),
    /// `[attr^="value"]` — starts with the value.
    Prefix(String),
    /// `[attr$="value"]` — ends with the value.
    Suffix(String),
    /// `[attr*="value"]` — contains the value.
    Substring(String),
}

/// Pseudo-classes supported as data (matched in `rustium-style`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PseudoClass {
    /// `:first-child`.
    FirstChild,
    /// `:last-child`.
    LastChild,
    /// `:root`.
    Root,
    /// `:empty`.
    Empty,
    /// `:not(…)`: matches when none of the argument compounds match.
    Not(Vec<CompoundSelector>),
}

/// One simple selector component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimpleSelector {
    /// An element tag name (lowercase, HTML namespace).
    Tag(String),
    /// A class token.
    Class(String),
    /// An id.
    Id(String),
    /// The universal selector `*`.
    Universal,
    /// An attribute selector.
    Attribute {
        /// Attribute name (lowercase; HTML attribute names are
        /// case-insensitive).
        name: String,
        /// The match operation.
        matcher: AttributeMatcher,
    },
    /// A pseudo-class.
    Pseudo(PseudoClass),
}

/// A compound selector: all components must match the same element
/// (`div.note#main`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompoundSelector {
    /// The compound's components (AND semantics).
    pub components: Vec<SimpleSelector>,
}

/// The combinator joining two compounds of a complex selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    /// Descendant (whitespace): any ancestor.
    Descendant,
    /// Child (`>`): the parent element.
    Child,
    /// Next sibling (`+`): the immediately preceding element sibling.
    NextSibling,
    /// Subsequent sibling (`~`): any preceding element sibling.
    SubsequentSibling,
}

/// A complex selector: compounds joined by combinators. The rightmost
/// compound is the subject; `compounds[i]` is joined to `compounds[i+1]`
/// by `combinators[i]`.
///
/// `div.a > p, span` parses into two [`Selector`]s (selector lists are
/// handled by [`Rule::selectors`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selector {
    /// The compounds, leftmost first.
    pub compounds: Vec<CompoundSelector>,
    /// The combinators; exactly one fewer than `compounds`.
    pub combinators: Vec<Combinator>,
}

impl Selector {
    /// A single-compound selector (the common case).
    #[must_use]
    pub fn compound(components: Vec<SimpleSelector>) -> Self {
        Self {
            compounds: vec![CompoundSelector { components }],
            combinators: Vec::new(),
        }
    }
}

/// Selector specificity per CSS: (ids, classes, tags), lexicographic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Specificity {
    /// Number of id selectors.
    pub ids: u32,
    /// Number of class selectors.
    pub classes: u32,
    /// Number of tag selectors.
    pub tags: u32,
}

/// A typed declaration: property name and parsed value.
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration {
    /// Lowercase property name.
    pub property: String,
    /// The parsed value.
    pub value: Value,
    /// Whether the declaration carried `!important`.
    pub important: bool,
}

/// One style rule: selectors plus declarations.
#[derive(Debug, Clone)]
pub struct Rule {
    /// Alternative selectors; any may match.
    pub selectors: Vec<Selector>,
    /// The rule's declarations in source order.
    pub declarations: Vec<Declaration>,
    /// Media query lists enclosing this rule via `@media` blocks,
    /// outermost first; the rule applies only when every list
    /// matches (ADR-0063). Empty for unconditional rules. Consumers
    /// must filter with [`media_matches`]; the style cascade ignores
    /// this field.
    pub media: Vec<String>,
}

/// One recorded `@import` statement (ADR-0062, ADR-0063).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// The import target URL as written.
    pub url: String,
    /// Whitespace-normalized media query list tail, if the import
    /// was conditioned (`@import url(x) screen;`). `None` means
    /// unconditional. Supports/layer tails are not recorded (the
    /// import is counted ignored instead).
    pub media: Option<String>,
}

/// A parsed stylesheet.
#[derive(Debug, Clone, Default)]
pub struct Stylesheet {
    /// `@import` statements in source order: unconditional and
    /// media-conditioned ones (ADR-0062, ADR-0063). Imports after a
    /// non-`@charset` construct are not recorded.
    pub imports: Vec<Import>,
    /// Rules in source order.
    pub rules: Vec<Rule>,
    /// Number of top-level rules skipped because they could not be parsed.
    pub ignored_rules: usize,
    /// Number of declarations skipped because they could not be parsed.
    pub ignored_declarations: usize,
}

/// The named colors supported by the implemented subset (a fixed,
/// documented set; the full CSS color system arrives with a later color
/// phase).
#[must_use]
pub fn named_color(name: &str) -> Option<Color> {
    let c = |r: u8, g: u8, b: u8, a: u8| Color { r, g, b, a };
    match name {
        "black" => Some(c(0, 0, 0, 255)),
        "white" => Some(c(255, 255, 255, 255)),
        "red" => Some(c(255, 0, 0, 255)),
        "green" => Some(c(0, 128, 0, 255)),
        "lime" => Some(c(0, 255, 0, 255)),
        "blue" => Some(c(0, 0, 255, 255)),
        "yellow" => Some(c(255, 255, 0, 255)),
        "cyan" | "aqua" => Some(c(0, 255, 255, 255)),
        "magenta" | "fuchsia" => Some(c(255, 0, 255, 255)),
        "gray" | "grey" => Some(c(128, 128, 128, 255)),
        "silver" => Some(c(192, 192, 192, 255)),
        "maroon" => Some(c(128, 0, 0, 255)),
        "olive" => Some(c(128, 128, 0, 255)),
        "navy" => Some(c(0, 0, 128, 255)),
        "teal" => Some(c(0, 128, 128, 255)),
        "purple" => Some(c(128, 0, 128, 255)),
        "orange" => Some(c(255, 165, 0, 255)),
        "transparent" => Some(Color::TRANSPARENT),
        _ => None,
    }
}

/// Parses a color value: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, or a
/// named color from the subset table.
#[must_use]
pub fn parse_color(text: &str) -> Option<Color> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let nibble = |c: char| c.to_digit(16).map(|d| u8::try_from(d).unwrap_or(0));
        let pair = |chars: &[char]| -> Option<u8> {
            match chars {
                [a, b] => Some(nibble(*a)? * 16 + nibble(*b)?),
                _ => None,
            }
        };
        let expand = |c: char| -> Option<u8> {
            let d = nibble(c)?;
            Some(d * 16 + d)
        };
        let chars: Vec<char> = hex.chars().collect();
        return match chars.len() {
            3 => Some(Color {
                r: expand(chars[0])?,
                g: expand(chars[1])?,
                b: expand(chars[2])?,
                a: 255,
            }),
            4 => Some(Color {
                r: expand(chars[0])?,
                g: expand(chars[1])?,
                b: expand(chars[2])?,
                a: expand(chars[3])?,
            }),
            6 => Some(Color {
                r: pair(&chars[0..2])?,
                g: pair(&chars[2..4])?,
                b: pair(&chars[4..6])?,
                a: 255,
            }),
            8 => Some(Color {
                r: pair(&chars[0..2])?,
                g: pair(&chars[2..4])?,
                b: pair(&chars[4..6])?,
                a: pair(&chars[6..8])?,
            }),
            _ => None,
        };
    }
    named_color(text.to_ascii_lowercase().as_str())
}

/// Parses a length: a CSS-pixel value (`12px`) or a bare `0`.
#[must_use]
pub fn parse_length(text: &str) -> Option<Px> {
    let text = text.trim();
    if let Some(px) = text.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().filter(|v| *v >= 0.0);
    }
    // Bare zero is unitless per CSS.
    if text == "0" {
        return Some(0.0);
    }
    None
}

/// Parses a length with the implemented units: `px`, `%`, `em`, `rem`
/// and a bare `0`.
#[must_use]
pub fn parse_length_value(text: &str) -> Option<Length> {
    let text = text.trim();
    let (value, unit) = if let Some(value) = text.strip_suffix("px") {
        (value, LengthUnit::Px)
    } else if let Some(value) = text.strip_suffix('%') {
        (value, LengthUnit::Percent)
    } else if let Some(value) = text.strip_suffix("rem") {
        (value, LengthUnit::Rem)
    } else if let Some(value) = text.strip_suffix("em") {
        (value, LengthUnit::Em)
    } else if text == "0" {
        return Some(Length::px(0.0));
    } else {
        return None;
    };
    let value = value.trim().parse::<f32>().ok()?;
    if value < 0.0 {
        return None;
    }
    Some(Length { value, unit })
}

fn parse_length_value_or_value(text: &str) -> Option<Value> {
    let length = parse_length_value(text)?;
    if length.unit == LengthUnit::Px {
        Some(Value::Length(length.value))
    } else {
        Some(Value::RelativeLength(length))
    }
}

/// Parses a typed declaration value based on the property name: known
/// properties are validated strictly; unknown properties keep their value
/// as an identifier (the style stage ignores them).
#[must_use]
#[allow(clippy::too_many_lines)]
fn parse_value(property: &str, text: &str) -> Option<Value> {
    match property {
        "margin" if text.trim().eq_ignore_ascii_case("auto") => {
            Some(Value::MarginAuto(Sides::uniform(true)))
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left"
            if text.trim().eq_ignore_ascii_case("auto") =>
        {
            let mut sides = Sides::uniform(false);
            match property {
                "margin-top" => sides.top = true,
                "margin-right" => sides.right = true,
                "margin-bottom" => sides.bottom = true,
                _ => sides.left = true,
            }
            Some(Value::MarginAuto(sides))
        }
        "margin" | "padding" => {
            let parts: Vec<&str> = text.split_ascii_whitespace().collect();
            let sides: Sides<Length> = match parts.len() {
                1 => Sides::uniform(parse_length_value(parts[0])?),
                2 => Sides::from_vertical_horizontal(
                    parse_length_value(parts[0])?,
                    parse_length_value(parts[1])?,
                ),
                3 => Sides {
                    top: parse_length_value(parts[0])?,
                    right: parse_length_value(parts[1])?,
                    bottom: parse_length_value(parts[2])?,
                    left: parse_length_value(parts[1])?,
                },
                4 => Sides {
                    top: parse_length_value(parts[0])?,
                    right: parse_length_value(parts[1])?,
                    bottom: parse_length_value(parts[2])?,
                    left: parse_length_value(parts[3])?,
                },
                _ => return None,
            };
            if sides.top.unit == sides.right.unit
                && sides.right.unit == sides.bottom.unit
                && sides.bottom.unit == sides.left.unit
                && sides.top.unit == LengthUnit::Px
            {
                Some(Value::Box(Sides {
                    top: sides.top.value,
                    right: sides.right.value,
                    bottom: sides.bottom.value,
                    left: sides.left.value,
                }))
            } else {
                Some(Value::RelativeSides(sides))
            }
        }
        "color" | "background-color" | "border-color" => Some(Value::Color(parse_color(text)?)),
        "width" | "height" | "min-width" | "max-width" | "min-height" | "max-height"
        | "border-width" | "font-size" | "flex-basis" | "top" | "right" | "bottom" | "left" => {
            parse_length_value_or_value(text)
        }
        "gap" => {
            let first = text.split_whitespace().next().unwrap_or_default();
            parse_length_value_or_value(first)
        }
        "flex-grow" | "flex-shrink" => {
            let number = text.trim().parse::<f32>().ok()?;
            (number >= 0.0).then_some(Value::Number(number))
        }
        "flex-wrap" => {
            let ident = text.trim().to_ascii_lowercase();
            match ident.as_str() {
                "nowrap" | "wrap" => Some(Value::Ident(ident)),
                _ => None,
            }
        }
        "grid-template-areas" => {
            let mut rows = Vec::new();
            let mut rest = text.trim();
            while let Some(start) = rest.find('"') {
                let after = &rest[start + 1..];
                let end = after.find('"')?;
                rows.push(
                    after[..end]
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                );
                rest = after[end + 1..].trim();
            }
            (!rows.is_empty() && rest.is_empty()).then_some(Value::GridAreas(rows))
        }
        "grid-column" | "grid-row" => {
            let ident = text.trim().to_ascii_lowercase();
            let span = ident
                .strip_prefix("span ")
                .and_then(|value| value.trim().parse::<u32>().ok())
                .unwrap_or(1);
            if span > 0 {
                Some(Value::Integer(span))
            } else {
                None
            }
        }
        "display" => {
            let ident = text.trim().to_ascii_lowercase();
            match ident.as_str() {
                "block" | "inline" | "inline-block" | "none" | "flex" | "grid" => {
                    Some(Value::Ident(ident))
                }
                _ => None, // Other display values are a later phase.
            }
        }
        "position" => {
            let ident = text.trim().to_ascii_lowercase();
            match ident.as_str() {
                "static" | "relative" | "absolute" => Some(Value::Ident(ident)),
                _ => None,
            }
        }
        "overflow" => {
            let ident = text.trim().to_ascii_lowercase();
            match ident.as_str() {
                "visible" | "hidden" | "auto" | "scroll" => Some(Value::Ident(ident)),
                _ => None,
            }
        }
        "box-sizing" => {
            let ident = text.trim().to_ascii_lowercase();
            match ident.as_str() {
                "content-box" | "border-box" => Some(Value::Ident(ident)),
                _ => None,
            }
        }
        _ => {
            let ident = text.trim().to_ascii_lowercase();
            if ident.is_empty() {
                return None;
            }
            Some(Value::Ident(ident))
        }
    }
}

/// Whether `c` may start a CSS identifier (subset: ASCII letters,
/// underscore, hyphen).
fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c == '-'
}

/// Whether `c` may continue a CSS identifier.
fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// Consumes an identifier from the char stream.
fn take_ident(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    let mut name = String::new();
    while let Some(&c) = chars.peek() {
        if is_ident_char(c) {
            name.push(c);
            chars.next();
        } else {
            break;
        }
    }
    if name.is_empty() { None } else { Some(name) }
}

/// Consumes a balanced `(...)` group from the char stream; the opening
/// `(` must already be consumed. Returns the inner text.
fn take_balanced_group(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Option<String> {
    let mut inner = String::new();
    let mut depth = 1usize;
    loop {
        let c = chars.next()?;
        match c {
            '(' => {
                depth += 1;
                inner.push(c);
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(inner);
                }
                inner.push(c);
            }
            _ => inner.push(c),
        }
    }
}

/// Skips whitespace in the char stream.
fn skip_ws(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) {
    while matches!(chars.peek(), Some(c) if c.is_ascii_whitespace()) {
        chars.next();
    }
}

/// Parses an attribute selector; the opening `[` must already be
/// consumed.
fn parse_attribute_selector(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<SimpleSelector> {
    skip_ws(chars);
    let name = take_ident(chars)?.to_ascii_lowercase();
    skip_ws(chars);
    let matcher = match chars.peek().copied() {
        Some(']') => {
            chars.next();
            AttributeMatcher::Exists
        }
        Some('=') => {
            chars.next();
            parse_attribute_value(chars)?
        }
        Some(op @ ('~' | '^' | '$' | '*' | '|')) => {
            chars.next();
            if chars.next() != Some('=') {
                return None;
            }
            let value = parse_attribute_value_text(chars)?;
            skip_ws(chars);
            if chars.next() != Some(']') {
                return None;
            }
            match op {
                '~' => AttributeMatcher::Includes(value),
                '^' => AttributeMatcher::Prefix(value),
                '$' => AttributeMatcher::Suffix(value),
                '*' => AttributeMatcher::Substring(value),
                _ => AttributeMatcher::DashMatch(value),
            }
        }
        _ => return None,
    };
    Some(SimpleSelector::Attribute { name, matcher })
}

/// Parses and consumes an attribute selector value (quoted or bare),
/// then the closing `]`.
fn parse_attribute_value(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<AttributeMatcher> {
    let value = parse_attribute_value_text(chars)?;
    skip_ws(chars);
    if chars.next() != Some(']') {
        return None;
    }
    Some(AttributeMatcher::Equals(value))
}

/// Parses an attribute selector value: a quoted string (no escapes in
/// the subset) or a bare identifier, without consuming the closing `]`.
fn parse_attribute_value_text(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<String> {
    skip_ws(chars);
    match chars.peek().copied() {
        Some(quote @ ('"' | '\'')) => {
            chars.next();
            let mut value = String::new();
            loop {
                match chars.next()? {
                    c if c == quote => break,
                    c => value.push(c),
                }
            }
            Some(value)
        }
        _ => take_ident(chars),
    }
}

/// Parses one compound selector from the char stream.
#[must_use]
fn parse_compound(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Option<CompoundSelector> {
    let mut components = Vec::new();
    while let Some(&c) = chars.peek() {
        match c {
            '*' => {
                chars.next();
                components.push(SimpleSelector::Universal);
            }
            '#' | '.' => {
                chars.next();
                let name = take_ident(chars)?;
                components.push(if c == '#' {
                    SimpleSelector::Id(name)
                } else {
                    SimpleSelector::Class(name)
                });
            }
            '[' => {
                chars.next();
                components.push(parse_attribute_selector(chars)?);
            }
            ':' => {
                chars.next();
                // Pseudo-elements (::before etc.) are unsupported.
                if chars.peek() == Some(&':') {
                    return None;
                }
                let name = take_ident(chars)?.to_ascii_lowercase();
                if chars.peek() == Some(&'(') {
                    chars.next();
                    let inner = take_balanced_group(chars)?;
                    if name != "not" {
                        // Other functional pseudo-classes are
                        // unsupported.
                        return None;
                    }
                    let mut arguments = Vec::new();
                    for argument in inner.split(',') {
                        let argument = argument.trim();
                        if argument.is_empty() {
                            return None;
                        }
                        let mut argument_chars = argument.chars().peekable();
                        arguments.push(parse_compound(&mut argument_chars)?);
                    }
                    components.push(SimpleSelector::Pseudo(PseudoClass::Not(arguments)));
                } else {
                    let pseudo = match name.as_str() {
                        "first-child" => PseudoClass::FirstChild,
                        "last-child" => PseudoClass::LastChild,
                        "root" => PseudoClass::Root,
                        "empty" => PseudoClass::Empty,
                        _ => return None,
                    };
                    components.push(SimpleSelector::Pseudo(pseudo));
                }
            }
            c if is_ident_start(c) => {
                let tag = take_ident(chars)?.to_ascii_lowercase();
                components.push(SimpleSelector::Tag(tag));
            }
            _ => break,
        }
    }
    if components.is_empty() {
        return None;
    }
    Some(CompoundSelector { components })
}

/// Parses a complex selector (compounds joined by combinators).
#[must_use]
pub fn parse_selector(text: &str) -> Option<Selector> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut chars = text.chars().peekable();
    let mut whitespace_before = false;
    let mut after_combinator = false;
    loop {
        while matches!(chars.peek(), Some(c) if c.is_ascii_whitespace()) {
            chars.next();
            whitespace_before = true;
        }
        let explicit = match chars.peek() {
            Some('>') => Some(Combinator::Child),
            Some('+') => Some(Combinator::NextSibling),
            Some('~') => Some(Combinator::SubsequentSibling),
            _ => None,
        };
        if let Some(combinator) = explicit {
            if compounds.is_empty() {
                return None;
            }
            chars.next();
            skip_ws(&mut chars);
            combinators.push(combinator);
            whitespace_before = false;
            after_combinator = true;
            // A combinator must be followed by a compound.
            chars.peek()?;
            continue;
        }
        if !compounds.is_empty() && !after_combinator {
            if !whitespace_before {
                return None; // Unreachable in practice: a compound stops
                // only at whitespace, a combinator, or EOF.
            }
            combinators.push(Combinator::Descendant);
        }
        compounds.push(parse_compound(&mut chars)?);
        whitespace_before = false;
        after_combinator = false;
        if chars.peek().is_none() {
            break;
        }
    }
    Some(Selector {
        compounds,
        combinators,
    })
}

/// Computes a complex selector's specificity (sum over compounds).
#[must_use]
pub fn specificity(selector: &Selector) -> Specificity {
    let mut total = Specificity::default();
    for compound in &selector.compounds {
        let s = specificity_of_compound(compound);
        total.ids += s.ids;
        total.classes += s.classes;
        total.tags += s.tags;
    }
    total
}

/// Computes a compound selector's specificity.
///
/// Per Selectors Level 3/4: ids count at the id level; class, attribute
/// and pseudo-class selectors count at the class level (`:not()` also
/// adds its most specific argument); tag names count at the tag level;
/// the universal selector adds nothing.
#[must_use]
pub fn specificity_of_compound(compound: &CompoundSelector) -> Specificity {
    let mut s = Specificity::default();
    for component in &compound.components {
        match component {
            SimpleSelector::Id(_) => s.ids += 1,
            SimpleSelector::Class(_) | SimpleSelector::Attribute { .. } => s.classes += 1,
            SimpleSelector::Pseudo(pseudo) => {
                s.classes += 1;
                if let PseudoClass::Not(arguments) = pseudo {
                    let mut best = Specificity::default();
                    for argument in arguments {
                        let a = specificity_of_compound(argument);
                        if (a.ids, a.classes, a.tags) > (best.ids, best.classes, best.tags) {
                            best = a;
                        }
                    }
                    s.ids += best.ids;
                    s.classes += best.classes;
                    s.tags += best.tags;
                }
            }
            SimpleSelector::Tag(_) => s.tags += 1,
            SimpleSelector::Universal => {}
        }
    }
    s
}

/// Strips `/* ... */` comments (non-nested, per CSS).
#[must_use]
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("/*") {
        let (before, after) = rest.split_at(start);
        out.push_str(before);
        match after.find("*/") {
            Some(end) => rest = &after[end + 2..],
            None => return out, // Unterminated comment swallows the rest.
        }
    }
    out.push_str(rest);
    out
}

/// Splits a declaration value into (important, value text): recognizes a
/// trailing `!important` / `! important` (case-insensitive, per CSS).
fn split_important(value: &str) -> (bool, &str) {
    const IMPORTANT: &str = "important";
    let trimmed = value.trim_end();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_suffix(IMPORTANT) {
        // `rest` is the lowercased prefix; the un-lowercased text has the
        // same length.
        let before = &trimmed[..rest.len()];
        let before = before.trim_end();
        if let Some(rest) = before.strip_suffix('!') {
            return (true, rest.trim_end());
        }
    }
    (false, value.trim())
}

/// Splits a selector list on top-level commas only: commas inside
/// brackets, functional pseudo-class arguments or quoted strings do not
/// split (`:not(a, b)` stays one selector).
fn split_selector_list(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth_paren = 0usize;
    let mut depth_bracket = 0usize;
    let mut quote: Option<char> = None;
    let mut start = 0usize;
    for (index, c) in text.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '(' => depth_paren += 1,
            ')' => depth_paren = depth_paren.saturating_sub(1),
            '[' => depth_bracket += 1,
            ']' => depth_bracket = depth_bracket.saturating_sub(1),
            ',' if depth_paren == 0 && depth_bracket == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Parses the declaration list of an inline `style` attribute.
///
/// Unsupported properties/values are skipped, matching the fail-soft
/// policy of [`parse`]. The style stage applies the result after the
/// stylesheet cascade.
#[must_use]
pub fn parse_declarations(text: &str) -> Vec<Declaration> {
    let clean = strip_comments(text);
    let mut declarations = Vec::new();
    for declaration in clean.split(';') {
        let Some((property, value)) = declaration.split_once(':') else {
            continue;
        };
        let property = property.trim().to_ascii_lowercase();
        if property.is_empty() {
            continue;
        }
        let (important, value_text) = split_important(value);
        if value_text.is_empty() {
            continue;
        }
        if let Some(value) = parse_value(&property, value_text) {
            declarations.push(Declaration {
                property,
                value,
                important,
            });
        }
    }
    declarations
}

/// Parses a stylesheet from CSS text.
///
/// Parsing is permissive by design: rules and declarations that cannot be
/// parsed for the implemented subset are skipped and counted on the
/// returned [`Stylesheet`] rather than aborting the whole sheet.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn parse(text: &str) -> Stylesheet {
    let mut sheet = Stylesheet::default();
    let clean = strip_comments(text);

    let mut rest = clean.as_str();
    // `@import` is honored only before any other construct except
    // `@charset` (CSS cascade rules). Media-conditioned imports are
    // recorded with their condition (ADR-0063); supports/layer tails
    // are counted as ignored rules and not recorded.
    let mut seen_construct = false;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('@') {
            let semicolon = rest.find(';');
            let open = rest.find('{');
            if let Some(end) = semicolon.filter(|end| open.is_none_or(|open| *end < open)) {
                if handle_at_statement(&rest[..end], &mut sheet, seen_construct) {
                    seen_construct = true;
                }
                rest = &rest[end + 1..];
                continue;
            }
            if let Some(open) = open {
                // Block at-rule: `@media` blocks contribute their
                // inner rules tagged with the media condition
                // (ADR-0063); every other block at-rule
                // (`@font-face`, ...) is skipped whole, as before.
                let after_open = &rest[open + 1..];
                let Some(close) = find_matching_brace(after_open) else {
                    sheet.ignored_rules += 1;
                    break;
                };
                let body = &after_open[..close];
                let prelude = rest[..open].trim();
                seen_construct = true;
                rest = &after_open[close + 1..];
                if let Some(condition) = at_rule_prelude(prelude, "media") {
                    let mut inner = parse(body);
                    sheet.ignored_rules += inner.ignored_rules + inner.imports.len();
                    for rule in &mut inner.rules {
                        rule.media.insert(0, condition.clone());
                    }
                    sheet.rules.extend(inner.rules);
                } else {
                    sheet.ignored_rules += 1;
                }
                continue;
            }
            handle_at_statement(rest, &mut sheet, seen_construct);
            break;
        }

        let Some(open) = rest.find('{') else {
            // Trailing garbage that never opened a block.
            sheet.ignored_rules += 1;
            break;
        };
        seen_construct = true;
        let selector_text = rest[..open].trim();
        let after_open = &rest[open + 1..];
        let Some(close) = find_matching_brace(after_open) else {
            sheet.ignored_rules += 1;
            break;
        };
        let body = &after_open[..close];
        rest = &after_open[close + 1..];

        if selector_text.is_empty() {
            sheet.ignored_rules += 1;
            continue;
        }

        let selectors: Vec<Selector> = split_selector_list(selector_text)
            .into_iter()
            .filter_map(|s| parse_selector(s.trim()))
            .collect();
        if selectors.is_empty() {
            sheet.ignored_rules += 1;
            continue;
        }

        let mut declarations = Vec::new();
        for decl in body.split(';') {
            let Some((property, value)) = decl.split_once(':') else {
                if !decl.trim().is_empty() {
                    sheet.ignored_declarations += 1;
                }
                continue;
            };
            let property = property.trim().to_ascii_lowercase();
            if property.is_empty() {
                sheet.ignored_declarations += 1;
                continue;
            }
            let (important, value_text) = split_important(value);
            if value_text.is_empty() {
                sheet.ignored_declarations += 1;
                continue;
            }
            match parse_value(&property, value_text) {
                Some(value) => declarations.push(Declaration {
                    property,
                    value,
                    important,
                }),
                None => sheet.ignored_declarations += 1,
            }
        }

        // Rules whose declarations all failed to parse contribute nothing;
        // the selectors parsed fine, so this is not an error.
        if declarations.is_empty() {
            continue;
        }

        sheet.rules.push(Rule {
            selectors,
            declarations,
            media: Vec::new(),
        });
    }
    sheet
}

/// Handles one `;`-terminated at-rule statement (the text before the
/// `;`, or trailing text with no terminator). Returns whether the
/// statement counts as a construct that disqualifies later `@import`
/// rules: only `@charset` and `@import` itself do not.
fn handle_at_statement(statement: &str, sheet: &mut Stylesheet, seen_construct: bool) -> bool {
    let name_end = statement[1..]
        .find(|c: char| c.is_ascii_whitespace() || c == '(')
        .map_or(statement.len(), |index| index + 1);
    let name = statement[1..name_end].to_ascii_lowercase();
    match name.as_str() {
        "charset" => false,
        "import" => {
            match parse_import_url(&statement[name_end..]) {
                Some(url) if !seen_construct => sheet.imports.push(url),
                _ => sheet.ignored_rules += 1,
            }
            false
        }
        _ => {
            sheet.ignored_rules += 1;
            true
        }
    }
}

/// Extracts target and media tail of an `@import` statement tail
/// (`"x.css"` / `'x.css'` / `url(x.css)` in quoted or bare form).
/// Returns `None` for malformed statements and for tails this engine
/// cannot evaluate (`supports(...)`, `layer`).
fn parse_import_url(rest: &str) -> Option<Import> {
    let rest = rest.trim_start();
    let (url, remainder) = if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("url(") {
        let close = rest.find(')')?;
        (
            rest[4..close]
                .trim()
                .trim_matches(|c: char| c == '"' || c == '\''),
            &rest[close + 1..],
        )
    } else if rest.starts_with('"') || rest.starts_with('\'') {
        let quote = rest.chars().next()?;
        let end = rest[1..].find(quote)?;
        (&rest[1..=end], &rest[end + 2..])
    } else {
        return None;
    };
    let remainder = remainder.trim();
    let lowered = remainder.to_ascii_lowercase();
    if lowered.starts_with("supports") || lowered.starts_with("layer") {
        return None;
    }
    let url = url.trim();
    if url.is_empty() {
        return None;
    }
    Some(Import {
        url: url.to_owned(),
        media: if remainder.is_empty() {
            None
        } else {
            Some(remainder.split_whitespace().collect::<Vec<_>>().join(" "))
        },
    })
}

/// If `prelude` opens with `@<name>`, returns the
/// whitespace-normalized remainder after the at-rule name.
fn at_rule_prelude(prelude: &str, name: &str) -> Option<String> {
    let after = prelude.strip_prefix('@')?;
    if after.len() < name.len() || !after[..name.len()].eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = &after[name.len()..];
    if !rest.is_empty() && !rest.starts_with(|c: char| c.is_whitespace() || c == '(') {
        return None;
    }
    Some(rest.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Browsing medium for [`media_matches`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaMedium {
    /// Interactive screen rendering (the only medium the shell uses).
    Screen,
    /// Print rendering.
    Print,
}

/// Evaluates a media query list against a medium and viewport size
/// in CSS pixels (ADR-0063). Supported subset: comma-separated query
/// lists (OR), `only`/`not` modifiers, types `all`/`screen`/`print`,
/// and features `width`/`height` with `min-`/`max-` prefixes (px, or
/// em/rem at the initial 16px) plus `orientation`. Unknown types,
/// unknown features, range syntax and malformed queries never match
/// (`not` does not rescue them). An empty list matches everything.
#[must_use]
pub fn media_matches(query_list: &str, medium: MediaMedium, width: f32, height: f32) -> bool {
    if query_list.trim().is_empty() {
        return true;
    }
    split_media_list(query_list)
        .iter()
        .any(|query| eval_media_query(query, medium, width, height))
}

fn split_media_list(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0_usize;
    for (index, ch) in list.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&list[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

#[derive(Debug)]
enum MediaToken {
    Word(String),
    Group(String),
}

fn tokenize_media_query(query: &str) -> Option<Vec<MediaToken>> {
    let chars: Vec<char> = query.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0_usize;
    while index < chars.len() {
        match chars[index] {
            c if c.is_whitespace() => index += 1,
            '(' => {
                let start = index + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != ')' {
                    end += 1;
                }
                if end >= chars.len() {
                    return None;
                }
                tokens.push(MediaToken::Group(chars[start..end].iter().collect()));
                index = end + 1;
            }
            ')' => return None,
            _ => {
                let start = index;
                while index < chars.len()
                    && !chars[index].is_whitespace()
                    && chars[index] != '('
                    && chars[index] != ')'
                {
                    index += 1;
                }
                tokens.push(MediaToken::Word(
                    chars[start..index]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase(),
                ));
            }
        }
    }
    Some(tokens)
}

fn eval_media_query(query: &str, medium: MediaMedium, width: f32, height: f32) -> bool {
    let Some(tokens) = tokenize_media_query(query) else {
        return false;
    };
    let is_word = |token: Option<&MediaToken>, word: &str| matches!(token, Some(MediaToken::Word(found)) if found == word);
    let mut index = 0_usize;
    if is_word(tokens.get(index), "only") {
        index += 1;
    }
    let negate = if is_word(tokens.get(index), "not") {
        index += 1;
        true
    } else {
        false
    };
    // Optional media type; unknown types never match.
    let mut result = true;
    let mut need_and = false;
    if let Some(MediaToken::Word(word)) = tokens.get(index) {
        result = match word.as_str() {
            "all" => true,
            "screen" => medium == MediaMedium::Screen,
            "print" => medium == MediaMedium::Print,
            _ => return false,
        };
        index += 1;
        need_and = true;
    }
    while index < tokens.len() {
        if need_and {
            if !is_word(tokens.get(index), "and") {
                return false;
            }
            index += 1;
        }
        match tokens.get(index) {
            Some(MediaToken::Group(inner)) => {
                let Some(feature) = eval_media_feature(inner, width, height) else {
                    return false;
                };
                result = result && feature;
                index += 1;
                need_and = true;
            }
            _ => return false,
        }
    }
    if negate { !result } else { result }
}

fn eval_media_feature(inner: &str, width: f32, height: f32) -> Option<bool> {
    let inner = inner.trim().to_ascii_lowercase();
    match inner.split_once(':') {
        Some((name, value)) => {
            let (name, value) = (name.trim(), value.trim());
            match name {
                "width" | "min-width" | "max-width" | "height" | "min-height" | "max-height" => {
                    let limit = parse_media_length(value)?;
                    let actual = if name.contains("width") {
                        width
                    } else {
                        height
                    };
                    Some(if name.starts_with("min-") {
                        actual >= limit
                    } else if name.starts_with("max-") {
                        actual <= limit
                    } else {
                        (actual - limit).abs() <= 0.001
                    })
                }
                "orientation" => match value {
                    "portrait" => Some(height >= width),
                    "landscape" => Some(width > height),
                    _ => None,
                },
                _ => None,
            }
        }
        None => match inner.as_str() {
            "width" => Some(width > 0.0),
            "height" => Some(height > 0.0),
            _ => None,
        },
    }
}

fn parse_media_length(value: &str) -> Option<f32> {
    let (number, factor, had_unit) = if let Some(stripped) = value.strip_suffix("px") {
        (stripped, 1.0_f32, true)
    } else if let Some(stripped) = value.strip_suffix("rem") {
        (stripped, 16.0, true)
    } else if let Some(stripped) = value.strip_suffix("em") {
        (stripped, 16.0, true)
    } else {
        (value, 1.0, false)
    };
    let number: f32 = number.trim().parse().ok()?;
    if !number.is_finite() || number < 0.0 || (!had_unit && number != 0.0) {
        return None;
    }
    Some(number * factor)
}

/// Finds the index of the ``}`` matching the `{` that was just consumed,
/// accounting for nested blocks (e.g. inside unsupported at-rules).
fn find_matching_brace(text: &str) -> Option<usize> {
    let mut depth = 1usize;
    for (index, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selectors(text: &str) -> Vec<Selector> {
        split_selector_list(text)
            .into_iter()
            .filter_map(parse_selector)
            .collect()
    }

    fn single(text: &str) -> Selector {
        let mut all = selectors(text);
        assert_eq!(all.len(), 1, "expected exactly one selector: {text}");
        all.remove(0)
    }

    #[test]
    fn import_statements_are_recorded_before_rules() {
        let sheet = parse("@import \"a.css\"; @import url(b.css); p { color: red; }");
        assert_eq!(
            sheet.imports,
            vec![
                Import {
                    url: "a.css".to_owned(),
                    media: None
                },
                Import {
                    url: "b.css".to_owned(),
                    media: None
                },
            ]
        );
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.ignored_rules, 0);
    }

    #[test]
    fn import_after_a_rule_is_ignored() {
        let sheet = parse("p { color: red; } @import \"a.css\";");
        assert_eq!(sheet.imports, Vec::<Import>::new());
        assert_eq!(sheet.rules.len(), 1);
    }

    #[test]
    fn conditioned_import_is_recorded_with_its_media() {
        let sheet = parse("@import \"a.css\" screen and (min-width: 100px); p { color: red; }");
        assert_eq!(
            sheet.imports,
            vec![Import {
                url: "a.css".to_owned(),
                media: Some("screen and (min-width: 100px)".to_owned()),
            }]
        );
        assert_eq!(sheet.rules.len(), 1);
    }

    #[test]
    fn media_block_rules_carry_the_condition() {
        let sheet = parse("@media screen and (min-width: 100px) { p { color: red; } }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.rules[0].media,
            vec!["screen and (min-width: 100px)".to_owned()]
        );
        let sheet = parse("@media screen { @media (min-width: 100px) { p { color: red; } } }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.rules[0].media,
            vec!["screen".to_owned(), "(min-width: 100px)".to_owned()]
        );
    }

    #[test]
    fn media_query_subset_evaluation() {
        let screen = MediaMedium::Screen;
        assert!(media_matches("", screen, 800.0, 600.0));
        assert!(media_matches("screen", screen, 800.0, 600.0));
        assert!(media_matches("only screen", screen, 800.0, 600.0));
        assert!(!media_matches("print", screen, 800.0, 600.0));
        assert!(media_matches("not print", screen, 800.0, 600.0));
        assert!(!media_matches("tv", screen, 800.0, 600.0));
        assert!(media_matches("(min-width: 600px)", screen, 800.0, 600.0));
        assert!(!media_matches("(min-width: 600px)", screen, 500.0, 600.0));
        assert!(media_matches("(max-width: 900px)", screen, 800.0, 600.0));
        assert!(media_matches("(width: 800px)", screen, 800.0, 600.0));
        assert!(media_matches("(width)", screen, 800.0, 600.0));
        assert!(media_matches(
            "screen and (min-width: 40em)",
            screen,
            800.0,
            600.0
        ));
        assert!(!media_matches(
            "screen and (min-width: 60em)",
            screen,
            800.0,
            600.0
        ));
        assert!(media_matches(
            "(orientation: landscape)",
            screen,
            800.0,
            600.0
        ));
        assert!(!media_matches(
            "(orientation: portrait)",
            screen,
            800.0,
            600.0
        ));
        assert!(media_matches(
            "print, (min-width: 100px)",
            screen,
            800.0,
            600.0
        ));
        assert!(!media_matches("(hover: hover)", screen, 800.0, 600.0));
        assert!(!media_matches("(width >= 600px)", screen, 800.0, 600.0));
        assert!(!media_matches("screen and", screen, 800.0, 600.0));
        assert!(!media_matches("not (hover: hover)", screen, 800.0, 600.0));
    }

    #[test]
    fn charset_statement_does_not_eat_following_rule() {
        let sheet = parse("@charset \"utf-8\"; p { color: red; }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.ignored_rules, 0);
    }

    #[test]
    fn parses_basic_stylesheet() {
        let sheet = parse(
            "p, div.note { color: red; margin: 4px 8px; background-color: #0af; } #main { font-size: 20px; }",
        );
        assert_eq!(sheet.rules.len(), 2);
        assert_eq!(sheet.ignored_rules, 0);
        assert_eq!(sheet.ignored_declarations, 0);

        let first = &sheet.rules[0];
        assert_eq!(first.selectors.len(), 2);
        assert_eq!(
            first.selectors[0],
            Selector::compound(vec![SimpleSelector::Tag("p".into())])
        );
        assert_eq!(
            first.selectors[1],
            Selector::compound(vec![
                SimpleSelector::Tag("div".into()),
                SimpleSelector::Class("note".into())
            ])
        );
        assert_eq!(first.declarations.len(), 3);
        assert_eq!(
            first.declarations[1].value,
            Value::Box(Sides::from_vertical_horizontal(4.0, 8.0))
        );
        assert_eq!(
            first.declarations[2].value,
            Value::Color(Color {
                r: 0,
                g: 0xaa,
                b: 0xff,
                a: 255
            })
        );
    }

    #[test]
    fn parses_compound_selectors() {
        assert_eq!(
            single("#a.b.c"),
            Selector::compound(vec![
                SimpleSelector::Id("a".into()),
                SimpleSelector::Class("b".into()),
                SimpleSelector::Class("c".into())
            ])
        );
        assert_eq!(
            single("div"),
            Selector::compound(vec![SimpleSelector::Tag("div".into())])
        );
        assert_eq!(
            single("*"),
            Selector::compound(vec![SimpleSelector::Universal])
        );
    }

    #[test]
    fn parses_combinators() {
        let selector = single("div.a > p + span ~ em");
        assert_eq!(selector.compounds.len(), 4);
        assert_eq!(selector.combinators.len(), 3);
        assert_eq!(selector.combinators[0], Combinator::Child);
        assert_eq!(selector.combinators[1], Combinator::NextSibling);
        assert_eq!(selector.combinators[2], Combinator::SubsequentSibling);
        assert_eq!(
            selector.compounds[0].components,
            vec![
                SimpleSelector::Tag("div".into()),
                SimpleSelector::Class("a".into())
            ]
        );
        assert_eq!(
            selector.compounds[3].components,
            vec![SimpleSelector::Tag("em".into())]
        );

        // Whitespace is optional around explicit combinators.
        let tight = single("div>p");
        assert_eq!(tight.combinators, vec![Combinator::Child]);
        // Whitespace alone is the descendant combinator.
        assert_eq!(single("div p").combinators, vec![Combinator::Descendant]);
    }

    #[test]
    fn parses_attribute_selectors() {
        assert_eq!(
            single("[href]"),
            Selector::compound(vec![SimpleSelector::Attribute {
                name: "href".into(),
                matcher: AttributeMatcher::Exists,
            }])
        );
        assert_eq!(
            single("[data-x=\"a b\"]"),
            Selector::compound(vec![SimpleSelector::Attribute {
                name: "data-x".into(),
                matcher: AttributeMatcher::Equals("a b".into()),
            }])
        );
        assert_eq!(
            single("[lang|=en]"),
            Selector::compound(vec![SimpleSelector::Attribute {
                name: "lang".into(),
                matcher: AttributeMatcher::DashMatch("en".into()),
            }])
        );
        assert_eq!(
            single("a[href*='example']"),
            Selector::compound(vec![
                SimpleSelector::Tag("a".into()),
                SimpleSelector::Attribute {
                    name: "href".into(),
                    matcher: AttributeMatcher::Substring("example".into()),
                }
            ])
        );
    }

    #[test]
    fn parses_pseudo_classes() {
        assert_eq!(
            single("p:first-child"),
            Selector::compound(vec![
                SimpleSelector::Tag("p".into()),
                SimpleSelector::Pseudo(PseudoClass::FirstChild)
            ])
        );
        assert_eq!(
            single(":not(div, span)"),
            Selector::compound(vec![SimpleSelector::Pseudo(PseudoClass::Not(vec![
                CompoundSelector {
                    components: vec![SimpleSelector::Tag("div".into())]
                },
                CompoundSelector {
                    components: vec![SimpleSelector::Tag("span".into())]
                }
            ]))])
        );
        // Unsupported pseudo-classes and pseudo-elements are invalid.
        assert!(parse_selector(":nth-child(2)").is_none());
        assert!(parse_selector("p::before").is_none());
        assert!(parse_selector(":hover").is_none());
    }

    #[test]
    fn invalid_selectors_are_rejected() {
        assert!(parse_selector("").is_none());
        assert!(parse_selector("> p").is_none());
        assert!(parse_selector("div >").is_none());
        assert!(parse_selector("div#").is_none());
        assert!(parse_selector("[unclosed").is_none());
    }

    #[test]
    fn specificity_counts_components() {
        assert_eq!(
            specificity(&single("#a.b.c")),
            Specificity {
                ids: 1,
                classes: 2,
                tags: 0
            }
        );
        assert_eq!(
            specificity(&single("div")),
            Specificity {
                ids: 0,
                classes: 0,
                tags: 1
            }
        );
        // Attribute and pseudo-class selectors count at the class level.
        assert_eq!(
            specificity(&single("[href]:first-child")),
            Specificity {
                ids: 0,
                classes: 2,
                tags: 0
            }
        );
        // `:not()` adds its most specific argument.
        assert_eq!(
            specificity(&single(":not(#x)")),
            Specificity {
                ids: 1,
                classes: 1,
                tags: 0
            }
        );
        // The universal selector adds nothing.
        assert_eq!(
            specificity(&single("*")),
            Specificity {
                ids: 0,
                classes: 0,
                tags: 0
            }
        );
        // Specificity is summed across the complex selector.
        assert_eq!(
            specificity(&single("#a div > .b span")),
            Specificity {
                ids: 1,
                classes: 1,
                tags: 2
            }
        );
    }

    #[test]
    fn comments_are_stripped() {
        let sheet = parse("/* header\n span { } */ p { color: green; } /* trailing");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(
            sheet.rules[0].declarations[0].value,
            Value::Color(Color {
                r: 0,
                g: 128,
                b: 0,
                a: 255
            })
        );
    }

    #[test]
    fn auto_margins_are_parsed() {
        let sheet = parse("p { margin: auto; } q { margin-left: auto; }");
        assert_eq!(
            sheet.rules[0].declarations[0].value,
            Value::MarginAuto(Sides::uniform(true))
        );
        let sides = match &sheet.rules[1].declarations[0].value {
            Value::MarginAuto(sides) => *sides,
            other => panic!("unexpected value {other:?}"),
        };
        assert!(sides.left && !sides.right && !sides.top && !sides.bottom);
        let mixed = parse("p { margin: 1px auto; }");
        assert_eq!(mixed.ignored_declarations, 1);
    }

    #[test]
    fn relative_lengths_are_parsed() {
        assert_eq!(
            parse_length_value("50%"),
            Some(Length {
                value: 50.0,
                unit: LengthUnit::Percent
            })
        );
        assert_eq!(
            parse_length_value("1.5em"),
            Some(Length {
                value: 1.5,
                unit: LengthUnit::Em
            })
        );
        assert_eq!(
            parse_length_value("2rem"),
            Some(Length {
                value: 2.0,
                unit: LengthUnit::Rem
            })
        );
        assert!(parse_length_value("-1em").is_none());
    }

    #[test]
    fn invalid_parts_are_counted_not_fatal() {
        let sheet = parse(
            "@media screen { p { color: red; } } p { color: #zz; margin: 1em; } .ok { color: blue; }",
        );
        // The `@media` rule is kept, tagged with its condition
        // (ADR-0063); filtering happens at sheet assembly.
        assert_eq!(sheet.rules.len(), 3);
        assert_eq!(sheet.ignored_rules, 0);
        assert_eq!(sheet.rules[0].media, vec!["screen".to_owned()]);
        // Only the bad color is ignored; `1em` is now a valid relative
        // length (ADR-0041).
        assert_eq!(sheet.ignored_declarations, 1);
        assert_eq!(
            sheet.rules[0].selectors[0],
            Selector::compound(vec![SimpleSelector::Tag("p".into())])
        );
        assert_eq!(
            sheet.rules[2].selectors[0],
            Selector::compound(vec![SimpleSelector::Class("ok".into())])
        );
    }

    #[test]
    fn important_is_parsed_case_insensitively() {
        let sheet =
            parse("p { color: red !important; margin: 1px ! IMPORTANT; } .x { color: blue; }");
        let declarations = &sheet.rules[0].declarations;
        assert_eq!(declarations.len(), 2);
        assert!(declarations[0].important);
        assert!(declarations[1].important);
        assert_eq!(declarations[1].value, Value::Box(Sides::uniform(1.0)));
        assert!(!sheet.rules[1].declarations[0].important);
    }

    #[test]
    fn box_shorthand_values() {
        let sheet = parse("p { margin: 1px 2px 3px 4px; padding: 5px 6px 7px; }");
        let declarations = &sheet.rules[0].declarations;
        assert_eq!(
            declarations[0].value,
            Value::Box(Sides {
                top: 1.0,
                right: 2.0,
                bottom: 3.0,
                left: 4.0
            })
        );
        assert_eq!(
            declarations[1].value,
            Value::Box(Sides {
                top: 5.0,
                right: 6.0,
                bottom: 7.0,
                left: 6.0
            })
        );
    }

    #[test]
    fn color_formats() {
        assert_eq!(
            parse_color("#f00"),
            Some(Color {
                r: 255,
                g: 0,
                b: 0,
                a: 255
            })
        );
        assert_eq!(
            parse_color("#00ff0080"),
            Some(Color {
                r: 0,
                g: 255,
                b: 0,
                a: 0x80
            })
        );
        assert_eq!(parse_color("TRANSPARENT"), Some(Color::TRANSPARENT));
        assert_eq!(parse_color("rebeccapurple"), None);
    }

    #[test]
    fn lengths() {
        assert_eq!(parse_length("12px"), Some(12.0));
        assert_eq!(parse_length("0"), Some(0.0));
        assert_eq!(parse_length("1em"), None);
        assert_eq!(parse_length("-4px"), None);
    }
}

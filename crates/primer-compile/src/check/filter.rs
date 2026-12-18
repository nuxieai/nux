//! CSS `filter` and `backdrop-filter` checking (`filter="blur(8px)"`,
//! `backdrop-filter="blur(20px) saturate(180%)"`, or `"none"`).
//!
//! Parsed by [`primer_plan::property::filter`], resolving any `drop-shadow(...)`
//! color (hex, theme token, or `light-dark()`) for light and dark schemes, and
//! stored as canonical CSS text in [`Shown::Filter`] / [`Shown::BackdropFilter`].

use core::ops::Range;

use primer_plan::property::filter::{self, DropShadow, ElementFilter, MAX_BLUR_PT, Wrong};

use super::Checker;
use crate::checked::{Colors, Shown};
use crate::refusals as ids;
use crate::syntax::{self as syn, Span};
use crate::words;

enum Hue {
    Raised,
    Hex,
    Word,
}

fn hue_hint(color: &str) -> String {
    let lower = color.to_ascii_lowercase();
    let starts = |name: &str| lower.starts_with(name);
    if lower == "transparent" {
        "a clear color is `#` and eight hex digits ending `00`, such as `#00000000`".to_string()
    } else if lower == "white" {
        "write white as `#ffffff`".to_string()
    } else if lower == "black" {
        "write black as `#000000`".to_string()
    } else if starts("rgb(") || starts("rgba(") || starts("hsl(") || starts("hsla(") || starts("oklch(") || starts("color(") {
        "write the color as `#` and its hex digits, with two more for its alpha".to_string()
    } else if starts("var(") {
        "a token of the theme is named bare inside `drop-shadow(...)`, such as `ink`".to_string()
    } else if starts("currentcolor") {
        "write the color itself, `#` and its hex digits or a token of the theme".to_string()
    } else {
        "a `drop-shadow(...)` color is `#` and its hex digits, a token of the theme, or `light-dark()`".to_string()
    }
}

fn wrong_message(property: &str, wrong: &Wrong<Hue>, written: &str) -> Option<String> {
    Some(match wrong {
        Wrong::Empty => format!("`{property}` takes one or more CSS filter functions in quotes, or `none`: leave `{property}` out for no filter"),
        Wrong::Unclosed => format!("a `(` in `{property}` is never closed"),
        Wrong::ExtraWithNone => format!("`none` stands alone in `{property}`, with no filter functions beside it"),
        Wrong::NotFunction => format!("`{written}` is not a CSS filter function: write a call such as `blur(12px)` or `none`"),
        Wrong::UnsupportedFunction => format!(
            "`{written}(...)` is not supported in `{property}`: supported functions are `blur`, `drop-shadow`, `brightness`, `contrast`, `saturate`, `grayscale`, `hue-rotate`, `sepia`, and `invert`"
        ),
        Wrong::UnsupportedBackdropFunction => format!(
            "`{written}(...)` is not supported in `{property}`: supported backdrop functions are `blur`, `saturate`, `brightness`, and `contrast`"
        ),
        Wrong::DuplicateFunction => format!("`{written}(...)` is written more than once in `{property}`: combine it into one call"),
        Wrong::BadArguments => format!("`{property}` expects a single argument inside `{written}`"),
        Wrong::NegativeBlur => format!("a blur radius must be 0 or more, and `{written}` is below 0"),
        Wrong::BlurTooLarge => format!("a blur radius cannot exceed `{MAX_BLUR_PT}px`, and `{written}` is larger"),
        Wrong::LengthUnit => format!("filter lengths are points (`12` or `12px`), and `{written}` is not"),
        Wrong::FactorValue => format!("`{written}` is not a valid non-negative number or percentage (such as `1.2` or `120%`)"),
        Wrong::AngleValue => format!("`{written}` is not a valid angle (use `deg`, `rad`, `turn`, `grad`, or `0`)"),
        Wrong::DropShadowTooFewLengths => "`drop-shadow(...)` takes at least two lengths (x and y offset) and a color, such as `drop-shadow(0 8px 16px #00000040)`".to_string(),
        Wrong::DropShadowTooManyLengths => format!("`drop-shadow(...)` takes at most three lengths (x, y, and optional blur — no spread), and `{written}` is a fourth"),
        Wrong::DropShadowColorBetweenLengths => "write `drop-shadow(...)`'s color before or after its lengths, not between them".to_string(),
        Wrong::DropShadowTwoColors => format!("`drop-shadow(...)` takes one color, and `{written}` is a second"),
        Wrong::DropShadowNoColor => "`drop-shadow(...)` needs a color (`#` hex, a theme token, or `light-dark()`), such as `drop-shadow(0 8px 16px #00000040)`".to_string(),
        Wrong::Color(Hue::Raised) => return None,
        Wrong::Color(Hue::Hex) => format!("`{written}` is no color: a color is `#` and three, four, six or eight hex digits"),
        Wrong::Color(Hue::Word) => format!("`{written}` is not a color `drop-shadow(...)` takes: {}", hue_hint(written)),
    })
}

fn inside(text: &str, at: Span, range: &Range<usize>) -> Span {
    let column = |byte: usize| {
        let characters = text.get(..byte).map_or(0, |before| before.chars().count());
        at.start.column.saturating_add(1).saturating_add(u32::try_from(characters).unwrap_or(u32::MAX))
    };
    Span::new(syn::Pos::new(at.start.line, column(range.start)), syn::Pos::new(at.start.line, column(range.end)))
}

impl<'a> Checker<'a> {
    /// Checks a quoted CSS `filter="..."` value, returning canonical light/dark
    /// CSS text in [`Shown::Filter`].
    pub(super) fn filter(&mut self, file: usize, text: &str, at: Span) -> Option<Shown> {
        self.meter.charge(text.len());
        let parsed = match filter::read_filter(text, |color, range| self.filter_color(file, color, inside(text, at, &range))) {
            Ok(parsed) => parsed,
            Err(problem) => {
                let written = text.get(problem.at.clone()).unwrap_or_default();
                if let Some(message) = wrong_message(words::FILTER, &problem.wrong, written) {
                    let place = if problem.at.is_empty() { at } else { inside(text, at, &problem.at) };
                    self.refuse(file, place, ids::STYLE_FILTER, message, ids::STYLE_FILTER.remedy());
                }
                return None;
            }
        };
        let (light_ds, dark_ds) = match parsed.drop_shadow {
            None => (None, None),
            Some(DropShadow { offset_x, offset_y, blur, color: (light, dark) }) => (
                Some(DropShadow { offset_x, offset_y, blur, color: light }),
                Some(DropShadow { offset_x, offset_y, blur, color: dark }),
            ),
        };
        let light = filter::text_filter(&ElementFilter {
            blur: parsed.blur,
            brightness: parsed.brightness,
            contrast: parsed.contrast,
            saturate: parsed.saturate,
            grayscale: parsed.grayscale,
            hue_rotate: parsed.hue_rotate,
            sepia: parsed.sepia,
            invert: parsed.invert,
            drop_shadow: light_ds,
        });
        let dark = filter::text_filter(&ElementFilter {
            blur: parsed.blur,
            brightness: parsed.brightness,
            contrast: parsed.contrast,
            saturate: parsed.saturate,
            grayscale: parsed.grayscale,
            hue_rotate: parsed.hue_rotate,
            sepia: parsed.sepia,
            invert: parsed.invert,
            drop_shadow: dark_ds,
        });
        Some(Shown::Filter(Colors::new(light, dark)))
    }

    /// Checks a quoted CSS `backdrop-filter="..."` value, returning canonical
    /// CSS text in [`Shown::BackdropFilter`].
    pub(super) fn backdrop_filter(&mut self, file: usize, text: &str, at: Span) -> Option<Shown> {
        self.meter.charge(text.len());
        let parsed = match filter::read_backdrop_filter::<Hue>(text) {
            Ok(parsed) => parsed,
            Err(problem) => {
                let written = text.get(problem.at.clone()).unwrap_or_default();
                if let Some(message) = wrong_message(words::BACKDROP_FILTER, &problem.wrong, written) {
                    let place = if problem.at.is_empty() { at } else { inside(text, at, &problem.at) };
                    self.refuse(file, place, ids::STYLE_FILTER, message, ids::STYLE_FILTER.remedy());
                }
                return None;
            }
        };
        Some(Shown::BackdropFilter(Colors::one(filter::text_backdrop_filter(&parsed))))
    }

    fn filter_color(&mut self, file: usize, color: &str, at: Span) -> Result<(String, String), Hue> {
        self.meter.charge(color.len());
        if color.starts_with('#') {
            return match primer_plan::property::look::color(color) {
                Some(_) => Ok((color.to_string(), color.to_string())),
                None => Err(Hue::Hex),
            };
        }
        if let Some(token) = self.token_names.get(color).and_then(|&token| self.tokens.get(token)) {
            let token = token.syntax;
            let light = token.light.text.clone();
            let dark = token.dark.as_ref().map_or_else(|| light.clone(), |dark| dark.text.clone());
            return Ok((light, dark));
        }
        if !color.starts_with(words::LIGHT_DARK) {
            return Err(Hue::Word);
        }
        let read = crate::expr::Cursor::of(color, at.start).and_then(|mut cursor| {
            let value = cursor.expression()?;
            cursor.finish()?;
            Ok(value)
        });
        match read {
            Ok(value) if syn::is_light_dark(&value) => self.light_dark(file, &value).ok_or(Hue::Raised),
            Ok(_) => Err(Hue::Word),
            Err(refused) => {
                self.raise(super::from_reader(file, *refused));
                Err(Hue::Raised)
            }
        }
    }

    pub(super) fn filter_unquoted(&mut self, file: usize, property: &str, value: &syn::Expr) {
        let example = if property == words::BACKDROP_FILTER {
            "backdrop-filter=\"blur(20px) saturate(180%)\""
        } else {
            "filter=\"blur(8px) brightness(1.05)\""
        };
        let message = if matches!(value.kind, syn::ExprKind::None) {
            format!("write `none` in quotes for `{property}`: `{property}=\"none\"`")
        } else {
            format!("`{property}` is written in quotes, such as `{example}`, or `{property}=\"none\"`")
        };
        self.refuse(file, value.span, ids::STYLE_FILTER, message, ids::STYLE_FILTER.remedy());
    }
}

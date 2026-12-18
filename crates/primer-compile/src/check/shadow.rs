//! A shadow under a box: `box-shadow="0 4 12 #00000040"` or
//! `box-shadow="none"`, written in quotes. It is read by the one reader
//! the run-time half reads it with ([`primer_plan::property::shadow::read`]), its
//! color read as a color of the look is (`#` and its hex digits, a token
//! of the theme, `light-dark()`), and held as its canonical text in light
//! and in dark ([`Shown::Shadow`]). What the reader refuses is refused
//! where it is written (`style.shadow`), with the nearest form that draws.

use core::ops::Range;

use primer_plan::property::shadow::{self, Parsed, Shadow, Wrong};

use super::Checker;
use crate::checked::{Colors, Shown};
use crate::refusals as ids;
use crate::syntax::{self as syn, Span};
use crate::words;

/// What is wrong with a shadow's color.
enum Hue {
    /// Refused already where it is written (`color.light_dark`, or the
    /// reader's own refusal of a `light-dark()`).
    Raised,
    /// `#` and characters that are no color.
    Hex,
    /// A word that is no token of the theme, or another form of color.
    Word,
}

/// How each form of a color CSS writes that a shadow does not take is
/// written here.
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
        "a token of the theme is named bare inside the shadow, such as `ink`".to_string()
    } else if starts("currentcolor") {
        "write the color itself, `#` and its hex digits or a token of the theme".to_string()
    } else {
        "a shadow's color is `#` and its hex digits, a token of the theme, or `light-dark()`".to_string()
    }
}

/// The message for what is wrong in a shadow's text, whose part `written`
/// is where it is.
fn wrong_message(wrong: &Wrong<Hue>, written: &str) -> Option<String> {
    let property = words::BOX_SHADOW;
    Some(match wrong {
        Wrong::Empty => format!("`{property}` takes two to four lengths and a color, such as `0 4 12 #00000040`, or `none`: a box with no shadow leaves `{property}` out"),
        Wrong::Unclosed => "the `(` in this shadow is never closed".to_string(),
        Wrong::Layered => format!("`{property}` takes one shadow under its box, and a comma separates a second here: wrap the box in another `box` that holds the second `{property}`"),
        Wrong::Inset => format!("`{property}` draws an outer shadow under its box, not `inset`: draw an inner edge or shade inside the box with `{}` or `border-width`", words::BACKGROUND_IMAGE),
        Wrong::ExtraWithNone => format!("`none` stands alone in `{property}`, with no lengths or color beside it"),
        Wrong::TooFewLengths => format!("`{property}` takes at least two lengths (across and down) and a color, such as `0 4 12 #00000040`"),
        Wrong::TooManyLengths => format!("`{property}` takes at most four lengths (across, down, blur and spread), and `{written}` is a fifth"),
        Wrong::NegativeBlur => format!("a shadow's blur radius is 0 or more, and `{written}` is below 0"),
        Wrong::LengthUnit => format!("a shadow's lengths are points, such as `4` or `4px`, and `{written}` is not"),
        Wrong::ColorBetweenLengths => "write the shadow's color before or after its lengths, not between them".to_string(),
        Wrong::TwoColors => format!("`{property}` takes one color, and `{written}` is a second"),
        Wrong::NoColor => format!("`{property}` needs a color beside its lengths, `#` and its hex digits, a token of the theme, or `light-dark()`, such as `0 4 12 #00000040`"),
        Wrong::Color(Hue::Raised) => return None,
        Wrong::Color(Hue::Hex) => format!("`{written}` is no color: a color is `#` and three, four, six or eight hex digits"),
        Wrong::Color(Hue::Word) => format!("`{written}` is not a color a shadow takes: {}", hue_hint(written)),
    })
}

/// Where the bytes `range` of `text`, written in quotes at `at`, are, as
/// if the text were written as it reads: [`Checker::look_text`] moves
/// what is refused to the whole value where it is not.
fn inside(text: &str, at: Span, range: &Range<usize>) -> Span {
    let column = |byte: usize| {
        // unmetered: one attribute's text, counted once for each place refused
        let characters = text.get(..byte).map_or(0, |before| before.chars().count());
        at.start.column.saturating_add(1).saturating_add(u32::try_from(characters).unwrap_or(u32::MAX))
    };
    Span::new(syn::Pos::new(at.start.line, column(range.start)), syn::Pos::new(at.start.line, column(range.end)))
}

impl<'a> Checker<'a> {
    /// The shadow `text`, quoted at `at`, gives `box-shadow`: its
    /// canonical text in light and in dark, its color `#` and its hex
    /// digits, or `"none"`, in the one form the run-time half reads back
    /// ([`shadow::text`]). `None` when it was refused (`style.shadow`, or
    /// `color.light_dark` inside a `light-dark()`).
    pub(super) fn shadow(&mut self, file: usize, text: &str, at: Span) -> Option<Shown> {
        self.meter.charge(text.len());
        let read = if self.app_profile {
            shadow::read_allowing_inset(text, |color, range| self.shadow_color(file, color, inside(text, at, &range)))
        } else {
            shadow::read(text, |color, range| self.shadow_color(file, color, inside(text, at, &range))).map(|parsed| (parsed, false))
        };
        let (read, inset) = match read {
            Ok(read) => read,
            Err(problem) => {
                let written = text.get(problem.at.clone()).unwrap_or_default();
                if let Some(message) = wrong_message(&problem.wrong, written) {
                    let place = if problem.at.is_empty() { at } else { inside(text, at, &problem.at) };
                    self.refuse(file, place, ids::STYLE_SHADOW, message, ids::STYLE_SHADOW.remedy());
                }
                return None;
            }
        };
        match read {
            Parsed::None => Some(Shown::Shadow(Colors::one(shadow::NONE.to_string()))),
            Parsed::Shadow(Shadow { offset_x, offset_y, blur, spread, color: (light, dark) }) => {
                let light = shadow::text(&Parsed::Shadow(Shadow { offset_x, offset_y, blur, spread, color: light }));
                let dark = shadow::text(&Parsed::Shadow(Shadow { offset_x, offset_y, blur, spread, color: dark }));
                let shown = Colors::new(light, dark);
                Some(if inset { Shown::InsetShadow(shown) } else { Shown::Shadow(shown) })
            }
        }
    }

    /// A shadow's color, written as `color` at `at`: its color in light
    /// and in dark, `#` and its hex digits, from `#` and its hex digits, a
    /// token of the theme or `light-dark()`.
    fn shadow_color(&mut self, file: usize, color: &str, at: Span) -> Result<(String, String), Hue> {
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

    /// A `box-shadow` written bare as `none`, a number or a color: refused
    /// with what to write instead (`style.shadow`).
    pub(super) fn shadow_unquoted(&mut self, file: usize, value: &syn::Expr) {
        let property = words::BOX_SHADOW;
        let message = if matches!(value.kind, syn::ExprKind::None) {
            format!("`{property}` takes quoted text: write `\"none\"` in quotes, or leave `{property}` out")
        } else {
            format!("`{property}` takes two to four lengths and a color in quotes, such as `\"0 4 12 #00000040\"`, or `\"none\"`")
        };
        self.refuse(file, value.span, ids::STYLE_SHADOW, message, ids::STYLE_SHADOW.remedy());
    }
}

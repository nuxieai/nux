//! A gradient behind a box: `background-image="linear-gradient(..)"` or
//! `"radial-gradient(..)"`, written out in quotes. It is read by the one
//! reader the run-time half reads it with ([`primer_plan::property::gradient::read`]),
//! each stop's color read as a color of the look is (`#` and its hex
//! digits, a token of the theme, `light-dark()`), and held as its text in
//! light and in dark ([`Shown::Gradient`]). What the reader refuses is
//! refused where it is written (`style.gradient`), with the nearest form
//! that draws.
//!
//! A gradient is drawn as it is written: one given as the view runs, one
//! two styles choose between, and one a `:disabled` part changes while
//! `disabled=` is worked out are refused, with the form that shows one of
//! two gradients ([`Checker::gradient_held`]).

use core::ops::Range;

use primer_plan::property::gradient::{self, Gradient, ShapeWrong, Stop, Wrong};

use super::Checker;
use crate::checked::{AttributeDecl, Colors, Shown};
use crate::refusals as ids;
use crate::syntax::{self as syn, Span};
use crate::words;

/// What is wrong with a stop's color.
enum Hue {
    /// Refused already where it is written (`color.light_dark`, or the
    /// reader's own refusal of a `light-dark()`).
    Raised,
    /// `#` and characters that are no color.
    Hex,
    /// A word that is no token of the theme, or another form of color.
    Word,
}

/// How each form of a color CSS writes that a gradient's stop does not
/// take is written here.
fn hue_hint(color: &str) -> String {
    let lower = color.to_ascii_lowercase();
    let starts = |name: &str| lower.starts_with(name);
    if lower == "transparent" {
        "a clear color is `#` and eight hex digits ending `00`: the color it fades from with `00` after its digits, such as `#ff8a0000`, keeps that hue as it fades".to_string()
    } else if lower == "white" {
        "write white as `#ffffff`".to_string()
    } else if lower == "black" {
        "write black as `#000000`".to_string()
    } else if starts("rgb(") || starts("rgba(") || starts("hsl(") || starts("hsla(") || starts("oklch(") || starts("color(") {
        "write the color as `#` and its hex digits, with two more for its alpha".to_string()
    } else if starts("var(") {
        "a token of the theme is named bare inside the gradient, such as `ink`".to_string()
    } else if starts("currentcolor") {
        "write the color itself, `#` and its hex digits or a token of the theme".to_string()
    } else {
        "each color is `#` and its hex digits, a token of the theme, or `light-dark()`".to_string()
    }
}

/// The message for what is wrong in a gradient's text, whose part
/// `written` is where it is.
fn wrong_message(wrong: &Wrong<Hue>, text: &str, written: &str) -> Option<String> {
    let property = words::BACKGROUND_IMAGE;
    let takes = format!("`{property}` takes one `{}(..)` or `{}(..)`", gradient::LINEAR, gradient::RADIAL);
    Some(match wrong {
        Wrong::NotGradient => return Some(not_gradient(text.trim())),
        Wrong::Unclosed => "the `(` that opens this gradient is never closed".to_string(),
        Wrong::Layered => format!(
            "{takes}, and a second layer follows it here: a color beneath it is `background-color`, and a second gradient goes on its own element, laid over this one in a `{}`",
            words::STACK
        ),
        Wrong::Empty => "an argument of this gradient is empty: a comma here has nothing before it".to_string(),
        Wrong::Direction => format!(
            "`to` takes a side, `top`, `right`, `bottom` or `left`, or a corner, such as `to top right`, and `{written}` is neither"
        ),
        Wrong::AngleUnit => format!("an angle is written with its unit: `{written}deg`, or `0.25turn`"),
        Wrong::Shape(shape) => shape_message(*shape, written),
        Wrong::Position => format!(
            "after `at` comes where the center is: one or two of `left`, `center`, `right`, `top`, `bottom`, a number of points and a percent, across then down, such as `at 50% 20%`; a side and an offset from it, such as `right 10px`, is written as the percent or the points from the left or the top, and `{written}` is none of these"
        ),
        Wrong::Stops => "a gradient takes two color stops at least, each a color, such as `linear-gradient(90deg, #ff8a00, #e52e71)`; one color alone is `background-color`".to_string(),
        Wrong::Color(Hue::Raised) => return None,
        Wrong::Color(Hue::Hex) => format!("`{written}` is no color: a color is `#` and three, four, six or eight hex digits"),
        Wrong::Color(Hue::Word) => format!("`{written}` is not a color a gradient takes: {}", hue_hint(written)),
        Wrong::StopPlace => format!(
            "a stop's place is a percent of the gradient's length, such as `40%`, and `{written}` is none: write the place as the percent it is of the box"
        ),
        Wrong::Hint => format!(
            "a percent alone between two stops, `{written}`, moves where the fade between them is halfway: write a stop of the color halfway between them at that place instead"
        ),
        Wrong::PlaceFirst => format!("a stop is its color, then its place, such as `#ff8a00 40%`, and `{written}` has its place first"),
        Wrong::Places => format!("a stop takes one place or two, such as `#ff8a00 20% 40%`, and `{written}` has more"),
        Wrong::TwoColors => format!("a stop has one color, and `{written}` has two: put a comma between two stops"),
        Wrong::PastEnd => format!(
            "this stop, `{written}`, is past where the gradient ends, and a radial gradient sized `closest-side`, `closest-corner`, `farthest-side` or by its lengths draws to 100%: place it at 100% or before, or leave the size out for `farthest-corner`"
        ),
    })
}

/// The message for a `background-image` that is no gradient.
fn not_gradient(text: &str) -> String {
    let property = words::BACKGROUND_IMAGE;
    let takes = format!("`{property}` takes one `{}(..)` or `{}(..)` in quotes", gradient::LINEAR, gradient::RADIAL);
    if text.starts_with("repeating-linear-gradient(") || text.starts_with("repeating-radial-gradient(") {
        format!("{takes}: a gradient that repeats is written as one with each repeat's stops written out, across the whole box")
    } else if text.starts_with("conic-gradient(") || text.starts_with("repeating-conic-gradient(") {
        format!("{takes}, and a gradient that turns around a point is neither: write a `{}(..)` from its center, or a `{}(..)` across the box", gradient::RADIAL, gradient::LINEAR)
    } else if text.starts_with("url(") || text.starts_with("image-set(") {
        format!("{takes}: a picture is an `{}` element, laid behind what it holds in a `{}`", words::IMAGE, words::STACK)
    } else if text == words::NONE {
        format!("{takes}: a box with no gradient leaves `{property}` out")
    } else if primer_plan::property::look::color(text).is_some() || text.starts_with("light-dark(") {
        format!("{takes}: one color alone is `background-color`")
    } else if text.is_empty() {
        format!("{takes}, and this is empty: a box with no gradient leaves `{property}` out")
    } else {
        format!("{takes}, and `{text}` is neither")
    }
}

/// The message for a radial gradient's shape and size that do not read.
fn shape_message(wrong: ShapeWrong, written: &str) -> String {
    match wrong {
        ShapeWrong::Word => format!(
            "a radial gradient's shape is `circle` or `ellipse`, and its size `closest-side`, `closest-corner`, `farthest-side`, `farthest-corner` or lengths, and `{written}` holds a word that is none of them"
        ),
        ShapeWrong::TwoShapes => "a radial gradient has one shape, `circle` or `ellipse`".to_string(),
        ShapeWrong::TwoSizes => "a radial gradient has one size: `closest-side`, `closest-corner`, `farthest-side`, `farthest-corner` or lengths".to_string(),
        ShapeWrong::WordAndLengths => "a radial gradient's size is a word or lengths, not both".to_string(),
        ShapeWrong::CirclePercent => "a circle's radius is a number of points, such as `circle 40px`; percents size an `ellipse`, two of them, such as `ellipse 50% 30%`".to_string(),
        ShapeWrong::EllipseOne => "an ellipse's size is two lengths, across and down, such as `ellipse 40px 20px`".to_string(),
        ShapeWrong::Lengths => "a circle's size is one length and an ellipse's two, across and down".to_string(),
        ShapeWrong::Negative => "a radial gradient's size is 0 or more".to_string(),
        ShapeWrong::Length => {
            format!("a radial gradient's size is a number of points, such as `40` or `40px`, or a percent, and `{written}` holds a length that is neither")
        }
    }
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
    /// The gradient `text`, quoted at `at`, gives `background-image`: its
    /// text in light and in dark, each color `#` and its hex digits, in the
    /// one form the run-time half reads back ([`gradient::text`]). `None`
    /// when it was refused (`style.gradient`, or `color.light_dark` inside
    /// a `light-dark()`).
    pub(super) fn gradient(&mut self, file: usize, text: &str, at: Span) -> Option<Shown> {
        self.meter.charge(text.len());
        let read = gradient::read(text, |color, range| self.stop_color(file, color, inside(text, at, &range)));
        let read = match read {
            Ok(read) => read,
            Err(problem) => {
                let written = text.get(problem.at.clone()).unwrap_or_default();
                if let Some(message) = wrong_message(&problem.wrong, text, written) {
                    self.refuse(file, inside(text, at, &problem.at), ids::STYLE_GRADIENT, message, ids::STYLE_GRADIENT.remedy());
                }
                return None;
            }
        };
        // Between two stops of different alpha, the stops that keep the
        // engine's straight mix on CSS's premultiplied one, in both schemes.
        let engine = |dark: bool| -> Option<Vec<Stop<u32>>> {
            let color = |stop: &Stop<(String, String)>| primer_plan::property::look::color(if dark { &stop.color.1 } else { &stop.color.0 });
            // unmetered: the stops of `text`, charged above
            read.stops.iter().map(|stop| color(stop).map(|color| Stop { color, position: stop.position })).collect()
        };
        let added = match (engine(false), engine(true)) {
            (Some(light), Some(dark)) => gradient::premultiplied(&light, &dark),
            _ => Vec::new(),
        };
        self.meter.charge(added.len());
        let hex = |color: u32| format!("#{:06x}{:02x}", color & 0x00ff_ffff, color >> 24);
        let side = |dark: bool| -> String {
            let mut stops = Vec::new();
            // unmetered: the stops added, charged above
            let mut extra = added.iter().peekable();
            // unmetered: the stops of `text` and those added, charged above
            for (index, stop) in read.stops.iter().enumerate() {
                stops.push(Stop { color: if dark { stop.color.1.clone() } else { stop.color.0.clone() }, position: stop.position });
                // unmetered: the stops added, in order, each taken once
                while let Some(one) = extra.next_if(|one| one.after == index) {
                    stops.push(Stop { color: hex(if dark { one.dark } else { one.light }), position: one.position });
                }
            }
            gradient::text(&Gradient { shape: read.shape, stops })
        };
        Some(Shown::Gradient(Colors::new(side(false), side(true))))
    }

    /// A stop's color, written as `color` at `at`: its color in light and
    /// in dark, `#` and its hex digits, from `#` and its hex digits, a
    /// token of the theme or `light-dark()`.
    fn stop_color(&mut self, file: usize, color: &str, at: Span) -> Result<(String, String), Hue> {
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

    /// A `background-image` written anything but in quotes: a gradient
    /// written bare is refused with the edit that quotes it
    /// (`value.unquoted`); a color, `none`, a choice and a value worked
    /// out as the view runs are refused with what to write instead
    /// (`style.gradient`).
    pub(super) fn gradient_unquoted(&mut self, file: usize, value: &syn::Expr) {
        let property = words::BACKGROUND_IMAGE;
        let written = self.written_at(file, value.span).unwrap_or_default();
        if written.starts_with(gradient::LINEAR) || written.starts_with(gradient::RADIAL) {
            self.look_unquoted(file, property, words::Takes::Gradient, value.span, Some(value));
            return;
        }
        let token = matches!(&value.kind, syn::ExprKind::Name(word) if self.token_names.contains_key(word.as_str()));
        let message = if matches!(value.kind, syn::ExprKind::Color(_)) || syn::is_light_dark(value) || token {
            format!("`{property}` takes one gradient in quotes: one color alone is `background-color`")
        } else if matches!(value.kind, syn::ExprKind::None) {
            format!("`{property}` takes one gradient in quotes: a box with no gradient leaves `{property}` out")
        } else if matches!(value.kind, syn::ExprKind::If { .. }) {
            format!(
                "`{property}` takes one gradient written out in quotes, and this one is chosen as the view runs: show one of two elements, each with its own gradient, with `{}`",
                words::IF
            )
        } else {
            format!(
                "`{property}` takes one gradient written out in quotes, and this one is worked out as the view runs: show one of two elements, each with its own gradient, with `{}`",
                words::IF
            )
        };
        self.refuse(file, value.span, ids::STYLE_GRADIENT, message, ids::STYLE_GRADIENT.remedy());
    }

    /// Refuses an element's `background-image` that is not one gradient
    /// where it is drawn: chosen between the styles `class=` names, at
    /// `class_at`, or changed by a style's `:disabled` part while
    /// `disabled=` is worked out as the view runs, at `disabled_at`.
    pub(super) fn gradient_held(&mut self, file: usize, class_at: Option<Span>, disabled: Option<(&Shown, Span)>, attributes: &[AttributeDecl]) {
        let property = words::BACKGROUND_IMAGE;
        // unmetered: an element's attributes, each read once
        let Some(attribute) = attributes.iter().find(|attribute| attribute.name.text == property) else { return };
        // What is drawn: the `:disabled` part alone where `disabled=` is
        // written `true`, the element's own value where it is written
        // `false` or not given, and else both, the part while it holds.
        let (value, part) = attribute.held(disabled.map(|(shown, _)| shown));
        if matches!(value, Shown::Chosen { .. })
            && let Some(at) = class_at
        {
            let message = format!(
                "this `{}=` chooses between styles that give `{property}` different gradients as the view runs, and a gradient is drawn as it is written: show one of two elements, each with its own style, with `{}`",
                words::CLASS,
                words::IF
            );
            self.refuse(file, at, ids::STYLE_GRADIENT, message, ids::STYLE_GRADIENT.remedy());
            return;
        }
        let Some((_, at)) = disabled else { return };
        if let Some((_, part)) = part
            && !self.same(part, value)
        {
            let message = format!(
                "the `{}{}` part of this element's style gives `{property}` another gradient, and `{}=` here is worked out as the view runs, while a gradient is drawn as it is written: show one of two elements, each with its own gradient, with `{}`",
                words::COLON,
                words::DISABLED,
                words::DISABLED,
                words::IF
            );
            self.refuse(file, at, ids::STYLE_GRADIENT, message, ids::STYLE_GRADIENT.remedy());
        }
    }
}

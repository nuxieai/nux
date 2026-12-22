//! A gradient behind a box, as CSS writes it in `background-image`:
//! `linear-gradient(...)` or `radial-gradient(...)`, read into its shape
//! and its color stops ([`read`]), written back in one form ([`text`]),
//! and the stops the engine draws ([`drawn`]).
//!
//! **One reading.** The compiler reads what an author wrote, each color
//! read by its own reader (a token of the theme, `light-dark()`), and
//! writes the gradient back with each color as `#` and its hex digits,
//! once for light and once for dark. The records are written from that
//! text, and a host's driver reads the same text when the machine writes
//! it as the scheme changes, so both reach the same stops through this one
//! reader ([`super::ValueKind::written`]).
//!
//! **What the engine draws.** A `LinearGradient` or `RadialGradient` under
//! the box's fill, with a `BoxGradient` that places it over the box's
//! padding box at each layout, as CSS places a background, and its
//! `GradientStop`s, each at a place from 0 to 1 (`third_party/nux/
//! docs/CSS_LAYOUT.md`, 4.1 and 4.2). A stop CSS places before 0 or past 1
//! is cut there, with the color CSS draws at that place ([`drawn`]).
//! CSS mixes two stops' colors with their alpha multiplied in, so a fade to
//! a clear color keeps the other color's hue; the engine mixes each channel
//! apart, so a clear stop takes the color of each stop beside it, one for
//! the band before it and one for the band after it.

use core::ops::Range;

/// The two gradients a box draws, by CSS's names.
pub const LINEAR: &str = "linear-gradient";
pub const RADIAL: &str = "radial-gradient";

/// A length in a gradient's shape or position: points, or a percent of
/// the box's padding box on its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Points(f64),
    Percent(f64),
}

/// A corner a linear gradient runs to: the angle CSS gives it depends on
/// the box's shape, so the engine works it out at each layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopRight,
    BottomRight,
    BottomLeft,
    TopLeft,
}

impl Corner {
    /// The engine's `toCorner`: 1 to top right, 2 to bottom right, 3 to
    /// bottom left, 4 to top left.
    pub fn engine(self) -> u32 {
        match self {
            Corner::TopRight => 1,
            Corner::BottomRight => 2,
            Corner::BottomLeft => 3,
            Corner::TopLeft => 4,
        }
    }

    fn words(self) -> &'static str {
        match self {
            Corner::TopRight => "top right",
            Corner::BottomRight => "bottom right",
            Corner::BottomLeft => "bottom left",
            Corner::TopLeft => "top left",
        }
    }
}

/// Which way a linear gradient runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Direction {
    /// CSS's degrees, 0 to the top and clockwise, from 0 up to 360. A side
    /// is its angle: `to right` is 90.
    Angle(f64),
    Corner(Corner),
}

/// How large a radial gradient's ending shape is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Size {
    FarthestCorner,
    FarthestSide,
    ClosestCorner,
    ClosestSide,
    /// Its radii, across and down; a circle's are one length twice.
    Radii(Length, Length),
}

impl Size {
    /// The engine's `size`: 0 farthest-corner, 1 farthest-side,
    /// 2 closest-corner, 3 closest-side, 4 its radii.
    pub fn engine(self) -> u32 {
        match self {
            Size::FarthestCorner => 0,
            Size::FarthestSide => 1,
            Size::ClosestCorner => 2,
            Size::ClosestSide => 3,
            Size::Radii(..) => 4,
        }
    }
}

/// A radial gradient's ending shape and where its center is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Radial {
    pub circle: bool,
    pub size: Size,
    pub x: Length,
    pub y: Length,
}

/// A gradient's shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    Linear(Direction),
    Radial(Radial),
}

/// A color stop: its color and its place along the gradient, a percent
/// of it, worked out as CSS works out a stop written with no place. It
/// may be before 0% or past 100%.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop<C> {
    pub color: C,
    pub position: f64,
}

/// A gradient read: its shape, and its stops in order, two at least, each
/// at or past the one before it.
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient<C> {
    pub shape: Shape,
    pub stops: Vec<Stop<C>>,
}

/// Why a text is not a gradient this reader reads, and where in the text:
/// the compiler says each in words for its author.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem<E> {
    pub at: Range<usize>,
    pub wrong: Wrong<E>,
}

/// What is wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum Wrong<E> {
    /// It does not start `linear-gradient(` or `radial-gradient(`.
    NotGradient,
    /// Its `(` is never closed.
    Unclosed,
    /// Something follows the gradient: a second one, or a color.
    Layered,
    /// An argument between two commas is empty.
    Empty,
    /// `to` and words that are not one side or one corner.
    Direction,
    /// A number with no unit where an angle goes.
    AngleUnit,
    /// A radial gradient's shape and size that do not read: what it says.
    Shape(ShapeWrong),
    /// A radial gradient's position, after `at`, that does not read.
    Position,
    /// Fewer than two color stops.
    Stops,
    /// A stop's color, as the color reader said.
    Color(E),
    /// A stop's place that is no percent: a length, or a number.
    StopPlace,
    /// A percent alone between two stops: CSS's color hint.
    Hint,
    /// A stop's place written before its color.
    PlaceFirst,
    /// A stop with more than two places.
    Places,
    /// A stop with two colors: a comma left out between two stops.
    TwoColors,
    /// A radial gradient with a size other than `farthest-corner`, with a
    /// stop past its end.
    PastEnd,
}

/// What is wrong with a radial gradient's shape and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeWrong {
    /// A word that is no shape and no size.
    Word,
    /// `circle` and `ellipse`, or one written twice.
    TwoShapes,
    /// Two sizes.
    TwoSizes,
    /// A size word and lengths.
    WordAndLengths,
    /// A circle's size as a percent.
    CirclePercent,
    /// An ellipse with one length.
    EllipseOne,
    /// A circle with two lengths, or more than two.
    Lengths,
    /// A length below 0.
    Negative,
    /// A length that is not points or a percent.
    Length,
}

type Read<T, E> = Result<T, Problem<E>>;

/// `text` read as a gradient, each stop's color read by `color`, which
/// is given the color as written and where it is in `text`, and says what
/// is wrong with it. A stop with two places is read once.
pub fn read<C: Clone, E>(text: &str, mut color: impl FnMut(&str, Range<usize>) -> Result<C, E>) -> Read<Gradient<C>, E> {
    let start = text.len().saturating_sub(text.trim_start().len());
    let trimmed = text.trim();
    let whole = start..start.saturating_add(trimmed.len());
    let fail = |at: Range<usize>, wrong| Err(Problem { at, wrong });
    let (radial, name) = if trimmed.starts_with(LINEAR) {
        (false, LINEAR)
    } else if trimmed.starts_with(RADIAL) {
        (true, RADIAL)
    } else {
        return fail(whole, Wrong::NotGradient);
    };
    let open = start.saturating_add(name.len());
    if text.get(open..open.saturating_add(1)) != Some("(") {
        return fail(whole, Wrong::NotGradient);
    }
    let body_start = open.saturating_add(1);
    let Some(close) = closing(text, body_start) else {
        return fail(whole, Wrong::Unclosed);
    };
    let after = close.saturating_add(1);
    let rest = text.get(after..).unwrap_or_default();
    if !rest.trim().is_empty() {
        let first = after.saturating_add(rest.len().saturating_sub(rest.trim_start().len()));
        return fail(first..whole.end, Wrong::Layered);
    }
    let body = text.get(body_start..close).unwrap_or_default();
    if body.trim().is_empty() {
        return fail(whole, Wrong::Stops);
    }
    let arguments = split(body, body_start, ',');
    if let Some((at, _)) = arguments.iter().find(|(_, argument)| argument.is_empty()) {
        return fail(*at..*at, Wrong::Empty);
    }
    let mut stops_from = 0;
    let shape = match arguments.first() {
        Some(&(at, first)) if radial => match radial_shape(first, at)? {
            Some(shape) => {
                stops_from = 1;
                Shape::Radial(shape)
            }
            None => Shape::Radial(Radial { circle: false, size: Size::FarthestCorner, x: Length::Percent(50.0), y: Length::Percent(50.0) }),
        },
        Some(&(at, first)) => match direction(first, at)? {
            Some(direction) => {
                stops_from = 1;
                Shape::Linear(direction)
            }
            None => Shape::Linear(Direction::Angle(180.0)),
        },
        None => Shape::Linear(Direction::Angle(180.0)),
    };
    let written = arguments.get(stops_from..).unwrap_or_default();
    let stops = stops(written, whole.clone(), &mut color)?;
    if let Shape::Radial(Radial { size, .. }) = shape
        && size != Size::FarthestCorner
        && stops.last().is_some_and(|stop| stop.position > 100.0)
    {
        let at = written.last().map_or(whole, |(at, argument)| *at..at.saturating_add(argument.len()));
        return fail(at, Wrong::PastEnd);
    }
    Ok(Gradient { shape, stops })
}

/// Where the `)` is that closes the bracket opened just before `from`.
fn closing(text: &str, from: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text.get(from..)?.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' if depth == 0 => return Some(from.saturating_add(offset)),
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// `text`, which starts at `offset` of the whole, split at each
/// `separator` outside brackets (a comma), or at runs of spaces when the
/// separator is a space: each part trimmed, with where it starts.
fn split<'t>(text: &'t str, offset: usize, separator: char) -> Vec<(usize, &'t str)> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut from = 0usize;
    let push = |parts: &mut Vec<(usize, &'t str)>, from: usize, to: usize| {
        let part = text.get(from..to).unwrap_or_default();
        let lead = part.len().saturating_sub(part.trim_start().len());
        let part = part.trim();
        if separator != ' ' || !part.is_empty() {
            parts.push((offset.saturating_add(from).saturating_add(lead), part));
        }
    };
    for (at, character) in text.char_indices() {
        match character {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 && (character == separator || (separator == ' ' && character.is_whitespace())) => {
                push(&mut parts, from, at);
                from = at.saturating_add(character.len_utf8());
            }
            _ => {}
        }
    }
    push(&mut parts, from, text.len());
    parts
}

/// A number as it is written: digits, a sign, a point, an exponent.
fn number(text: &str) -> Option<f64> {
    text.parse::<f64>().ok().filter(|number| number.is_finite())
}

/// Whether a word starts like a number.
fn numeric(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
}

/// A linear gradient's first argument, when it says which way it runs:
/// `to` and a side or a corner, or an angle with its unit. `None` when it
/// is the first stop.
fn direction<E>(argument: &str, at: usize) -> Read<Option<Direction>, E> {
    let whole = at..at.saturating_add(argument.len());
    let words: Vec<&str> = argument.split_whitespace().collect();
    if let Some(("to", sides)) = words.split_first().map(|(first, rest)| (*first, rest)) {
        let direction = match sides {
            ["top"] => Direction::Angle(0.0),
            ["right"] => Direction::Angle(90.0),
            ["bottom"] => Direction::Angle(180.0),
            ["left"] => Direction::Angle(270.0),
            ["top", "right"] | ["right", "top"] => Direction::Corner(Corner::TopRight),
            ["bottom", "right"] | ["right", "bottom"] => Direction::Corner(Corner::BottomRight),
            ["bottom", "left"] | ["left", "bottom"] => Direction::Corner(Corner::BottomLeft),
            ["top", "left"] | ["left", "top"] => Direction::Corner(Corner::TopLeft),
            _ => return Err(Problem { at: whole, wrong: Wrong::Direction }),
        };
        return Ok(Some(direction));
    }
    if let [word] = words.as_slice()
        && numeric(word)
    {
        return match angle(word) {
            Some(degrees) => Ok(Some(Direction::Angle(degrees))),
            None if number(word).is_some() => Err(Problem { at: whole, wrong: Wrong::AngleUnit }),
            // A percent or a length: the first stop's place, read there.
            None => Ok(None),
        };
    }
    Ok(None)
}

/// An angle as CSS writes it, in degrees from 0 up to 360: `deg`, `rad`,
/// `grad` or `turn`, or `0` alone.
fn angle(word: &str) -> Option<f64> {
    // Each unit's whole turn, and its degrees: whole turns are taken off in
    // the unit itself, before scaling, so an angle of any size stays finite.
    let units: [(&str, f64, f64); 4] = [("deg", 360.0, 1.0), ("grad", 400.0, 0.9), ("rad", core::f64::consts::TAU, 180.0 / core::f64::consts::PI), ("turn", 1.0, 360.0)];
    let degrees = match units.iter().find_map(|(unit, whole, scale)| word.strip_suffix(unit).and_then(number).map(|n| n.rem_euclid(*whole) * scale)) {
        Some(degrees) => degrees,
        None if number(word) == Some(0.0) => 0.0,
        None => return None,
    };
    let turned = degrees.rem_euclid(360.0);
    Some(if turned >= 360.0 { 0.0 } else { turned })
}

/// A length in a gradient's shape or position: a number of points, with
/// `px` or none, or a percent.
fn length(word: &str) -> Option<Length> {
    if let Some(percent) = word.strip_suffix('%').and_then(number) {
        return Some(Length::Percent(percent));
    }
    number(word.strip_suffix("px").unwrap_or(word)).map(Length::Points)
}

/// A radial gradient's first argument, when it is its shape, size and
/// position: `None` when it is the first stop.
fn radial_shape<E>(argument: &str, at: usize) -> Read<Option<Radial>, E> {
    let whole = at..at.saturating_add(argument.len());
    let words: Vec<&str> = argument.split_whitespace().collect();
    let shaped = words.first().is_some_and(|first| {
        matches!(*first, "circle" | "ellipse" | "closest-side" | "closest-corner" | "farthest-side" | "farthest-corner" | "at") || numeric(first)
    });
    if !shaped {
        return Ok(None);
    }
    let wrong = |wrong: ShapeWrong| Err(Problem { at: whole.clone(), wrong: Wrong::Shape(wrong) });
    let (shape_words, position) = match words.iter().position(|word| *word == "at") {
        Some(at) => (words.get(..at).unwrap_or_default(), Some(words.get(at.saturating_add(1)..).unwrap_or_default())),
        None => (words.as_slice(), None),
    };
    let mut circle = None;
    let mut keyword = None;
    let mut lengths = Vec::new();
    for word in shape_words {
        let size = match *word {
            "circle" | "ellipse" => {
                if circle.replace(*word == "circle").is_some() {
                    return wrong(ShapeWrong::TwoShapes);
                }
                continue;
            }
            "closest-side" => Size::ClosestSide,
            "closest-corner" => Size::ClosestCorner,
            "farthest-side" => Size::FarthestSide,
            "farthest-corner" => Size::FarthestCorner,
            other if numeric(other) => match length(other) {
                Some(length) => {
                    lengths.push(length);
                    continue;
                }
                None => return wrong(ShapeWrong::Length),
            },
            _ => return wrong(ShapeWrong::Word),
        };
        if keyword.replace(size).is_some() {
            return wrong(ShapeWrong::TwoSizes);
        }
    }
    if lengths.iter().any(|length| matches!(length, Length::Points(n) | Length::Percent(n) if *n < 0.0)) {
        return wrong(ShapeWrong::Negative);
    }
    let (circle, size) = match (circle, keyword, lengths.as_slice()) {
        (circle, keyword, []) => (circle.unwrap_or(false), keyword.unwrap_or(Size::FarthestCorner)),
        (_, Some(_), _) => return wrong(ShapeWrong::WordAndLengths),
        (None | Some(true), None, [radius @ Length::Points(_)]) => (true, Size::Radii(*radius, *radius)),
        (None | Some(true), None, [Length::Percent(_)]) => return wrong(ShapeWrong::CirclePercent),
        (None | Some(false), None, [x, y]) => (false, Size::Radii(*x, *y)),
        (Some(false), None, [_]) => return wrong(ShapeWrong::EllipseOne),
        _ => return wrong(ShapeWrong::Lengths),
    };
    let (x, y) = match position {
        Some(words) => match place(words) {
            Some(center) => center,
            None => return Err(Problem { at: whole, wrong: Wrong::Position }),
        },
        None => (Length::Percent(50.0), Length::Percent(50.0)),
    };
    Ok(Some(Radial { circle, size, x, y }))
}

/// The position after `at`: one or two of `left`, `center`, `right`,
/// `top`, `bottom` and lengths, as CSS reads them, across then down.
fn place(words: &[&str]) -> Option<(Length, Length)> {
    let center = Length::Percent(50.0);
    let across = |word: &str| match word {
        "left" => Some(Length::Percent(0.0)),
        "center" => Some(center),
        "right" => Some(Length::Percent(100.0)),
        _ => None,
    };
    let down = |word: &str| match word {
        "top" => Some(Length::Percent(0.0)),
        "center" => Some(center),
        "bottom" => Some(Length::Percent(100.0)),
        _ => None,
    };
    let measured = |word: &str| if numeric(word) { length(word) } else { None };
    match *words {
        [one] => match (down(one), across(one)) {
            (Some(y), _) if one != "center" => Some((center, y)),
            (_, Some(x)) => Some((x, center)),
            _ => Some((measured(one)?, center)),
        },
        // Two words go in either order; a length keeps its place.
        [first, second] if matches!(first, "top" | "bottom") || matches!(second, "left" | "right") => Some((across(second)?, down(first)?)),
        [first, second] => Some((across(first).or_else(|| measured(first))?, down(second).or_else(|| measured(second))?)),
        _ => None,
    }
}

/// The color stops, each a color and up to two percents, at the places
/// CSS gives the ones written with none.
fn stops<C: Clone, E>(arguments: &[(usize, &str)], whole: Range<usize>, color: &mut impl FnMut(&str, Range<usize>) -> Result<C, E>) -> Read<Vec<Stop<C>>, E> {
    let mut stops: Vec<(C, Option<f64>)> = Vec::new();
    for &(at, argument) in arguments {
        let span = at..at.saturating_add(argument.len());
        let fail = |wrong| Err(Problem { at: span.clone(), wrong });
        let words = split(argument, at, ' ');
        let mut places = Vec::new();
        let mut written: Option<(usize, &str)> = None;
        for &(word_at, word) in &words {
            let word_span = word_at..word_at.saturating_add(word.len());
            if let Some(percent) = word.strip_suffix('%').and_then(number) {
                places.push(percent);
            } else if number(word) == Some(0.0) {
                places.push(0.0);
            } else if numeric(word) {
                return Err(Problem { at: word_span, wrong: Wrong::StopPlace });
            } else if written.is_some() {
                return fail(Wrong::TwoColors);
            } else if !places.is_empty() {
                return fail(Wrong::PlaceFirst);
            } else {
                written = Some((word_at, word));
            }
        }
        let Some((color_at, written)) = written else {
            return fail(Wrong::Hint);
        };
        if places.len() > 2 {
            return fail(Wrong::Places);
        }
        let color_span = color_at..color_at.saturating_add(written.len());
        let read = match color(written, color_span.clone()) {
            Ok(read) => read,
            Err(error) => return Err(Problem { at: color_span, wrong: Wrong::Color(error) }),
        };
        match places.as_slice() {
            [] => stops.push((read, None)),
            [one] => stops.push((read, Some(*one))),
            [first, second] => {
                // A stop with two places is two stops of its color.
                stops.push((read.clone(), Some(*first)));
                stops.push((read, Some(*second)));
            }
            _ => return fail(Wrong::Places),
        }
    }
    if stops.len() < 2 {
        return Err(Problem { at: whole, wrong: Wrong::Stops });
    }
    // CSS's places for stops written with none: the first at 0%, the last
    // at 100%, and each run between two placed stops spread evenly; a place
    // before one already placed is that one's.
    if let Some(first) = stops.first_mut() {
        first.1 = Some(first.1.unwrap_or(0.0));
    }
    if let Some(last) = stops.last_mut() {
        last.1 = Some(last.1.unwrap_or(100.0));
    }
    let mut placed: Vec<f64> = Vec::with_capacity(stops.len());
    let mut anchor: (usize, f64) = (0, 0.0);
    for (index, (_, place)) in stops.iter().enumerate() {
        let Some(place) = place else {
            placed.push(f64::NAN);
            continue;
        };
        let place = if index == 0 { *place } else { place.max(anchor.1) };
        let gap = index.saturating_sub(anchor.0);
        if gap > 1 {
            // Weighed from each end, so two far places never overflow.
            for (offset, slot) in placed.iter_mut().enumerate().skip(anchor.0.saturating_add(1)) {
                let share = offset.saturating_sub(anchor.0) as f64 / gap as f64;
                *slot = anchor.1 * (1.0 - share) + place * share;
            }
        }
        placed.push(place);
        anchor = (index, place);
    }
    Ok(stops.into_iter().zip(placed).map(|((color, _), position)| Stop { color, position }).collect())
}

/// `gradient` in the one form the compiler writes and the reader reads
/// back: its shape and each stop with its place, each color as given.
pub fn text<C: AsRef<str>>(gradient: &Gradient<C>) -> String {
    let mut written = String::new();
    match gradient.shape {
        Shape::Linear(Direction::Angle(degrees)) => {
            written.push_str(LINEAR);
            written.push('(');
            written.push_str(&format!("{degrees}deg"));
        }
        Shape::Linear(Direction::Corner(corner)) => {
            written.push_str(LINEAR);
            written.push_str("(to ");
            written.push_str(corner.words());
        }
        Shape::Radial(Radial { circle, size, x, y }) => {
            written.push_str(RADIAL);
            written.push('(');
            written.push_str(if circle { "circle" } else { "ellipse" });
            match size {
                Size::FarthestCorner => written.push_str(" farthest-corner"),
                Size::FarthestSide => written.push_str(" farthest-side"),
                Size::ClosestCorner => written.push_str(" closest-corner"),
                Size::ClosestSide => written.push_str(" closest-side"),
                Size::Radii(across, _) if circle => {
                    written.push(' ');
                    written.push_str(&length_text(across));
                }
                Size::Radii(across, down) => {
                    written.push(' ');
                    written.push_str(&length_text(across));
                    written.push(' ');
                    written.push_str(&length_text(down));
                }
            }
            written.push_str(" at ");
            written.push_str(&length_text(x));
            written.push(' ');
            written.push_str(&length_text(y));
        }
    }
    for stop in &gradient.stops {
        written.push_str(", ");
        written.push_str(stop.color.as_ref());
        written.push(' ');
        written.push_str(&format!("{}%", stop.position));
    }
    written.push(')');
    written
}

fn length_text(length: Length) -> String {
    match length {
        Length::Points(points) => format!("{points}"),
        Length::Percent(percent) => format!("{percent}%"),
    }
}

/// A stop as the engine draws it: its place, from 0 to 1, and its color
/// on each side of it, 0xAARRGGBB. The two differ only for a clear stop
/// between two colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrawnStop {
    pub position: f32,
    pub before: u32,
    pub after: u32,
}

/// The color of the drawn stop `stop` of `drawn` on one side: after it,
/// or before it. The one reading of a stop's color, for the records and
/// for the machine's writes ([`super::ValueKind::GradientStop`]).
pub fn stop_color(drawn: &[DrawnStop], stop: u32, after: bool) -> Option<u32> {
    let drawn = drawn.get(usize::try_from(stop).ok()?)?;
    Some(if after { drawn.after } else { drawn.before })
}

/// The stops the engine draws for `stops`, in order: those CSS places from
/// 0 to 1, a stop at 0 and at 1 in place of those before and past them,
/// in the color CSS draws there, and one stop of the one color when only
/// one is left. How many there are and where they are depend on the
/// places alone, never on the colors.
pub fn drawn(stops: &[Stop<u32>]) -> Vec<DrawnStop> {
    let stops: Vec<Stop<u32>> = stops.iter().map(|stop| Stop { color: stop.color, position: stop.position / 100.0 }).collect();
    let mut cut: Vec<(u32, f64)> = Vec::with_capacity(stops.len());
    let mut previous: Option<&Stop<u32>> = None;
    for (index, stop) in stops.iter().enumerate() {
        let next = stops.get(index.saturating_add(1));
        if stop.position < 0.0 {
            match next {
                Some(next) if next.position > 0.0 => cut.push((mix(stop.color, next.color, -stop.position / (next.position - stop.position)), 0.0)),
                Some(_) => {}
                // Every stop is before the start: the last color fills.
                None => cut.push((stop.color, 0.0)),
            }
        } else if stop.position > 1.0 {
            match previous {
                Some(previous) if previous.position < 1.0 => cut.push((mix(previous.color, stop.color, (1.0 - previous.position) / (stop.position - previous.position)), 1.0)),
                Some(_) => {}
                // Every stop is past the end: the first color fills.
                None => cut.push((stop.color, 1.0)),
            }
            break;
        } else {
            cut.push((stop.color, stop.position));
        }
        previous = Some(stop);
    }
    if let [(color, position)] = cut.as_slice() {
        let (color, position) = (*color, *position);
        if position > 0.0 {
            cut.insert(0, (color, 0.0));
        } else {
            cut.push((color, 1.0));
        }
    }
    let clear = |color: u32| color >> 24 == 0;
    let hue = |found: Option<&(u32, f64)>| found.filter(|(color, _)| !clear(*color)).map(|(color, _)| color & 0x00FF_FFFF);
    (0..cut.len())
        .filter_map(|index| {
            let (color, position) = *cut.get(index)?;
            let position = super::look::narrow(position, false)?;
            if !clear(color) {
                return Some(DrawnStop { position, before: color, after: color });
            }
            let before = hue(index.checked_sub(1).and_then(|at| cut.get(at)));
            let after = hue(cut.get(index.saturating_add(1)));
            Some(DrawnStop { position, before: before.or(after).unwrap_or(color), after: after.or(before).unwrap_or(color) })
        })
        .collect()
}

/// How far, at most, a channel of the colors the engine draws between two
/// stops of different alpha strays from the colors CSS draws there, from 0
/// to 1: one step of a byte, before each added stop's color is written as
/// bytes ([`premultiplied`]), which strays half a step more.
pub const STRAY: f64 = 1.0 / 255.0;

/// A stop added after the stop at `after` of a gradient's, at `position`,
/// a percent of its length, in its color in light and in dark
/// ([`premultiplied`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Added {
    pub after: usize,
    pub position: f64,
    pub light: u32,
    pub dark: u32,
}

/// The stops to add between a gradient's stops, `light` and `dark` the same
/// stops in each scheme's colors, so the engine draws the colors CSS draws
/// between two stops of different alpha.
///
/// CSS mixes two stops' colors with their alpha multiplied in; the engine
/// mixes each channel apart. The two agree where the alphas are the same,
/// and where one stop is clear, whose hue [`drawn`] takes from its
/// neighbor; between others, the engine's straight line strays from CSS's
/// curve. Between two stops of alpha `a` and `b` whose widest channel
/// differs by `d`, a channel strays at most `d (√b - √a) / (√b + √a)`
/// (at the place whose alpha is `√(ab)`), so stops placed where the square
/// root of the alpha grows by an even share, few enough that no span
/// strays past [`STRAY`], keep the line within it. A place one scheme
/// needs is added in both, so the two draw the same stops.
pub fn premultiplied(light: &[Stop<u32>], dark: &[Stop<u32>]) -> Vec<Added> {
    let mut added = Vec::new();
    for index in 0..light.len().saturating_sub(1) {
        let next = index.saturating_add(1);
        let (Some(from), Some(to), Some(dark_from), Some(dark_to)) = (light.get(index), light.get(next), dark.get(index), dark.get(next)) else {
            continue;
        };
        // A hard edge has no span between its stops, and a span wholly
        // before 0% or past 100% is not drawn.
        if to.position <= from.position || to.position <= 0.0 || from.position >= 100.0 {
            continue;
        }
        let mut places = curve_places(from.color, to.color);
        places.extend(curve_places(dark_from.color, dark_to.color));
        crate::compact_sort::sort_by(&mut places, f64::total_cmp);
        places.dedup();
        added.extend(places.into_iter().map(|amount| Added {
            after: index,
            position: from.position * (1.0 - amount) + to.position * amount,
            light: mix(from.color, to.color, amount),
            dark: mix(dark_from.color, dark_to.color, amount),
        }));
    }
    added
}

/// Where, from 0 to 1 of the way from `from` to `to`, to add stops so the
/// engine's straight line between each two strays from CSS's mix by
/// [`STRAY`] at most: none where the alphas are the same, where either is
/// clear, or where the colors are one color.
fn curve_places(from: u32, to: u32) -> Vec<f64> {
    let channel = |color: u32, shift: u32| f64::from((color >> shift) & 0xff) / 255.0;
    let (alpha, last) = (channel(from, 24), channel(to, 24));
    if alpha <= 0.0 || last <= 0.0 || (alpha - last).abs() < f64::EPSILON {
        return Vec::new();
    }
    let widest = [16, 8, 0].into_iter().map(|shift| (channel(from, shift) - channel(to, shift)).abs()).fold(0.0, f64::max);
    // How far one span may stray for each part of the widest channel's
    // difference: past 1, no span strays that far.
    let share = STRAY / widest;
    if share >= 1.0 {
        return Vec::new();
    }
    let (root, last_root) = (alpha.sqrt(), last.sqrt());
    let spans = ((last_root / root).ln().abs() / ((1.0 + share) / (1.0 - share)).ln()).ceil();
    if spans <= 1.0 {
        return Vec::new();
    }
    let spans = spans as u32;
    (1..spans)
        .map(|step| {
            let root_here = root * (last_root / root).powf(f64::from(step) / f64::from(spans));
            (root_here * root_here - alpha) / (last - alpha)
        })
        .collect()
}

/// The color `amount` of the way from `from` to `to`, mixed with alpha
/// multiplied in, as CSS mixes the colors between two stops.
fn mix(from: u32, to: u32, amount: f64) -> u32 {
    let channel = |color: u32, shift: u32| f64::from((color >> shift) & 0xff) / 255.0;
    let byte = |value: f64| (value * 255.0).round().clamp(0.0, 255.0) as u32;
    let alpha = channel(from, 24) + (channel(to, 24) - channel(from, 24)) * amount;
    let mut mixed = byte(alpha) << 24;
    if alpha <= 0.0 {
        return mixed;
    }
    for shift in [16, 8, 0] {
        let from_part = channel(from, shift) * channel(from, 24);
        let to_part = channel(to, shift) * channel(to, 24);
        mixed |= byte((from_part + (to_part - from_part) * amount) / alpha) << shift;
    }
    mixed
}

/// The stops the engine draws for a gradient written in the one form,
/// each color `#` and its hex digits ([`text`]): `None` for a text that is
/// not one.
pub fn drawn_from(text: &str) -> Option<Vec<DrawnStop>> {
    let gradient = read(text, |color, _| super::look::color(color).ok_or(())).ok()?;
    Some(drawn(&gradient.stops))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    fn hex(text: &str) -> Gradient<u32> {
        read(text, |color, _| crate::property::look::color(color).ok_or(())).expect("a gradient")
    }

    fn problem(text: &str) -> Wrong<()> {
        read(text, |color, _| crate::property::look::color(color).ok_or(())).expect_err("no gradient").wrong
    }

    /// CSS Images 3, "linear-gradient() syntax": a side is its angle, a
    /// corner is kept for the box's shape, `0` alone is an angle, and the
    /// first argument that is no direction is the first stop.
    #[test]
    fn a_linear_gradient_runs_as_its_first_argument_says() {
        assert_eq!(hex("linear-gradient(#000, #fff)").shape, Shape::Linear(Direction::Angle(180.0)));
        assert_eq!(hex("linear-gradient(to right, #000, #fff)").shape, Shape::Linear(Direction::Angle(90.0)));
        assert_eq!(hex("linear-gradient(to left top, #000, #fff)").shape, Shape::Linear(Direction::Corner(Corner::TopLeft)));
        assert_eq!(hex("linear-gradient(0.25turn, #000, #fff)").shape, Shape::Linear(Direction::Angle(90.0)));
        assert_eq!(hex("linear-gradient(-90deg, #000, #fff)").shape, Shape::Linear(Direction::Angle(270.0)));
        assert_eq!(hex("linear-gradient(100grad, #000, #fff)").shape, Shape::Linear(Direction::Angle(90.0)));
        assert_eq!(hex("linear-gradient(0, #000, #fff)").shape, Shape::Linear(Direction::Angle(0.0)));
        assert_eq!(problem("linear-gradient(45, #000, #fff)"), Wrong::AngleUnit);
        assert_eq!(problem("linear-gradient(to middle, #000, #fff)"), Wrong::Direction);
    }

    /// CSS Images 3, "Color Stop Lists": the first stop with no place is at
    /// 0, the last at 1, a run between two placed stops is spread evenly,
    /// a place before an earlier one is that one's, and a stop with two
    /// places is two stops.
    #[test]
    fn stops_with_no_place_are_placed_as_css_places_them() {
        let places = |text: &str| hex(text).stops.iter().map(|stop| stop.position).collect::<Vec<f64>>();
        assert_eq!(places("linear-gradient(#000, #888, #fff)"), [0.0, 50.0, 100.0]);
        assert_eq!(places("linear-gradient(#000 20%, #111, #222, #fff 80%)"), [20.0, 40.0, 60.0, 80.0]);
        assert_eq!(places("linear-gradient(#000 60%, #fff 30%)"), [60.0, 60.0]);
        assert_eq!(places("linear-gradient(#000 10% 40%, #fff)"), [10.0, 40.0, 100.0]);
        assert_eq!(places("linear-gradient(#000 -50%, #fff 150%)"), [-50.0, 150.0]);
    }

    #[test]
    fn a_stop_is_a_color_then_its_places() {
        assert_eq!(problem("linear-gradient(#000, 30%, #fff)"), Wrong::Hint);
        assert_eq!(problem("linear-gradient(40% #000, #fff)"), Wrong::PlaceFirst);
        assert_eq!(problem("linear-gradient(#000 10px, #fff)"), Wrong::StopPlace);
        assert_eq!(problem("linear-gradient(#000 1% 2% 3%, #fff)"), Wrong::Places);
        assert_eq!(problem("linear-gradient(#000 10% #fff)"), Wrong::TwoColors);
        assert_eq!(problem("linear-gradient(#000)"), Wrong::Stops);
        assert_eq!(problem("linear-gradient(red, #fff)"), Wrong::Color(()));
        assert_eq!(problem("linear-gradient(#000, #fff), #fff"), Wrong::Layered);
        assert_eq!(problem("linear-gradient(#000, #fff"), Wrong::Unclosed);
        assert_eq!(problem("conic-gradient(#000, #fff)"), Wrong::NotGradient);
        assert_eq!(problem("linear-gradient(#000, , #fff)"), Wrong::Empty);
    }

    /// CSS Images 3, "radial-gradient() syntax": the initial shape is an
    /// ellipse to the farthest corner at the center; one length is a
    /// circle's radius, two an ellipse's; a position of one word puts the
    /// other axis at the center.
    #[test]
    fn a_radial_gradient_reads_its_shape_size_and_center() {
        let radial = |text: &str| match hex(text).shape {
            Shape::Radial(radial) => radial,
            Shape::Linear(_) => panic!("a radial gradient"),
        };
        let center = Length::Percent(50.0);
        assert_eq!(radial("radial-gradient(#000, #fff)"), Radial { circle: false, size: Size::FarthestCorner, x: center, y: center });
        assert_eq!(
            radial("radial-gradient(circle closest-side at 30% 40px, #000, #fff)"),
            Radial { circle: true, size: Size::ClosestSide, x: Length::Percent(30.0), y: Length::Points(40.0) }
        );
        assert_eq!(radial("radial-gradient(80px, #000, #fff)").size, Size::Radii(Length::Points(80.0), Length::Points(80.0)));
        assert_eq!(radial("radial-gradient(50% 40, #000, #fff)").size, Size::Radii(Length::Percent(50.0), Length::Points(40.0)));
        assert_eq!(radial("radial-gradient(at bottom, #000, #fff)").y, Length::Percent(100.0));
        assert_eq!(radial("radial-gradient(at bottom right, #000, #fff)").x, Length::Percent(100.0));
        assert_eq!(problem("radial-gradient(circle 50%, #000, #fff)"), Wrong::Shape(ShapeWrong::CirclePercent));
        assert_eq!(problem("radial-gradient(ellipse 40px, #000, #fff)"), Wrong::Shape(ShapeWrong::EllipseOne));
        assert_eq!(problem("radial-gradient(circle closest-side 40px, #000, #fff)"), Wrong::Shape(ShapeWrong::WordAndLengths));
        assert_eq!(problem("radial-gradient(at right 10px bottom 20px, #000, #fff)"), Wrong::Position);
        assert_eq!(problem("radial-gradient(closest-side, #000, #fff 120%)"), Wrong::PastEnd);
        assert!(read("radial-gradient(#000, #fff 120%)", |color, _| crate::property::look::color(color).ok_or(())).is_ok());
    }

    /// The form the compiler writes reads back as the gradient it was
    /// written from.
    #[test]
    fn the_one_form_reads_back_as_written() {
        for written in [
            "linear-gradient(to top right, #000 -10%, #ff000080 35%, #fff 120%)",
            "linear-gradient(33.5deg, #000, #fff)",
            "radial-gradient(circle 80px at left 10%, #000, #fff)",
            "radial-gradient(ellipse 50% 20 at 0 -5%, #000 0%, #fff)",
            "radial-gradient(farthest-side, #000, #fff)",
        ] {
            let gradient = read(written, |color, _| Ok::<String, ()>(color.to_owned())).expect("a gradient");
            let again = read(&text(&gradient), |color, _| Ok::<String, ()>(color.to_owned())).expect("its form reads back");
            assert_eq!(again, gradient, "{written} as {}", text(&gradient));
        }
    }

    /// Where a stop is cut at 0 or 1, the color CSS draws there, mixed with
    /// alpha multiplied in; a clear stop takes the hue of each stop beside
    /// it; one stop left fills the whole line.
    #[test]
    fn the_engine_draws_the_stops_css_places_from_0_to_1() {
        let drawn = |text: &str| drawn(&hex(text).stops);
        // Halfway from black at -100% to white at 100% is 50% gray at 0.
        let cut = drawn("linear-gradient(#000000 -100%, #ffffff 100%)");
        assert_eq!(cut, [DrawnStop { position: 0.0, before: 0xff80_8080, after: 0xff80_8080 }, DrawnStop { position: 1.0, before: 0xffff_ffff, after: 0xffff_ffff }]);
        let past = drawn("linear-gradient(#000000 0%, #ffffff 200%)");
        assert_eq!(past[1].after, 0xff80_8080);
        let fade = drawn("linear-gradient(#ff0000, #00000000, #0000ff)");
        assert_eq!(fade[1], DrawnStop { position: 0.5, before: 0x00ff_0000, after: 0x0000_00ff });
        let alone = drawn("linear-gradient(#ff0000 -20%, #00ff00 -10%)");
        assert_eq!(alone, [DrawnStop { position: 0.0, before: 0xff00_ff00, after: 0xff00_ff00 }, DrawnStop { position: 1.0, before: 0xff00_ff00, after: 0xff00_ff00 }]);
    }

    /// Each channel, from 0 to 1, of the color CSS draws `amount` of the
    /// way from `from` to `to`, mixed with alpha multiplied in (CSS Images
    /// 3, "Coloring the Gradient Line"), worked out here apart from [`mix`].
    fn css(from: u32, to: u32, amount: f64) -> [f64; 4] {
        let channel = |color: u32, shift: u32| f64::from((color >> shift) & 0xff) / 255.0;
        let (alpha, last) = (channel(from, 24), channel(to, 24));
        let mixed = alpha + (last - alpha) * amount;
        let part = |shift: u32| (channel(from, shift) * alpha * (1.0 - amount) + channel(to, shift) * last * amount) / mixed;
        [mixed, part(16), part(8), part(0)]
    }

    /// Each channel of the color the engine draws at `place` between the
    /// drawn stops `stops`: each channel mixed apart between the two stops
    /// beside it.
    fn engine(stops: &[DrawnStop], place: f64) -> [f64; 4] {
        let channel = |color: u32, shift: u32| f64::from((color >> shift) & 0xff) / 255.0;
        let after = stops.iter().position(|stop| f64::from(stop.position) >= place).expect("a stop at or past it").max(1);
        let (from, to) = (stops[after.saturating_sub(1)], stops[after]);
        let span = f64::from(to.position) - f64::from(from.position);
        let amount = if span > 0.0 { (place - f64::from(from.position)) / span } else { 0.0 };
        [24, 16, 8, 0].map(|shift| channel(from.after, shift) + (channel(to.before, shift) - channel(from.after, shift)) * amount)
    }

    /// The stops `stops`, in their light colors, with those
    /// [`premultiplied`] adds, as the engine draws them.
    fn followed(stops: &[Stop<u32>]) -> Vec<DrawnStop> {
        let added = premultiplied(stops, stops);
        let mut all = Vec::new();
        for (index, stop) in stops.iter().enumerate() {
            all.push(stop.clone());
            all.extend(added.iter().filter(|one| one.after == index).map(|one| Stop { color: one.light, position: one.position }));
        }
        drawn(&all)
    }

    /// Between two stops of different alpha, the stops added keep the
    /// engine's straight line within [`STRAY`] of CSS's mix, and half a
    /// step of a byte more for the added colors written as bytes; with
    /// none added the line strays far wider. Where the alphas are the
    /// same, an end is clear, or the colors differ only in alpha, none are
    /// added. A place one scheme needs is added in both.
    ///
    /// Oracle: CSS's premultiplied mix, worked out here ([`css`]), and
    /// what Chrome 158 paints: `linear-gradient(to right, #ff0000,
    /// #0000ff80)` over black reads (127, 0, 64) at its middle, the
    /// premultiplied mix, where a straight mix would read (95, 0, 96).
    #[test]
    fn stops_added_between_two_alphas_follow_css_s_mix() {
        let bound = STRAY * 1.5 + 1e-9;
        for (from, to) in [(0xffff_0000_u32, 0x8000_00ff_u32), (0xffff_0000, 0x1900_ff00), (0x0dff_0000, 0xff00_ff00), (0x8012_3456, 0xc0fe_dcba), (0xff00_0000, 0x01ff_ffff)] {
            let stops = [Stop { color: from, position: 0.0 }, Stop { color: to, position: 100.0 }];
            let line = followed(&stops);
            let straight = drawn(&stops);
            let (mut worst, mut unfollowed) = (0.0_f64, 0.0_f64);
            for sample in 0..=2000 {
                let place = f64::from(sample) / 2000.0;
                let expected = css(from, to, place);
                let stray = |drawn: [f64; 4]| drawn.iter().zip(expected).map(|(drawn, expected)| (drawn - expected).abs()).fold(0.0, f64::max);
                worst = worst.max(stray(engine(&line, place)));
                unfollowed = unfollowed.max(stray(engine(&straight, place)));
            }
            assert!(worst <= bound, "{from:08x} to {to:08x}: strays {} steps of a byte across {} stops", worst * 255.0, line.len());
            assert!(unfollowed > 4.0 * STRAY, "{from:08x} to {to:08x}: a straight line strays only {} steps", unfollowed * 255.0);
        }
        for (from, to) in [(0xffff_0000_u32, 0xff00_00ff_u32), (0xffff_0000, 0x0000_00ff), (0x80ff_0000, 0x8000_00ff), (0xffff_ffff, 0x40ff_ffff)] {
            let stops = [Stop { color: from, position: 0.0 }, Stop { color: to, position: 100.0 }];
            assert_eq!(premultiplied(&stops, &stops), [], "{from:08x} to {to:08x}");
        }
        let light = [Stop { color: 0xffff_0000, position: 0.0 }, Stop { color: 0xff00_00ff, position: 100.0 }];
        let dark = [Stop { color: 0xffff_0000, position: 0.0 }, Stop { color: 0x8000_00ff, position: 100.0 }];
        let added = premultiplied(&light, &dark);
        assert!(!added.is_empty(), "the places dark needs");
        assert!(added.iter().all(|one| one.light >> 24 == 0xff && one.dark >> 24 < 0xff), "each in light and in dark");
        let edge = [Stop { color: 0xffff_0000, position: 40.0 }, Stop { color: 0x8000_00ff, position: 40.0 }];
        assert_eq!(premultiplied(&edge, &edge), [], "no span at a hard edge");
    }

    /// An angle or a place as large as a number can be written is kept,
    /// and everything worked out from it stays a number: the form written
    /// back reads again, and the engine's stops are all placed.
    #[test]
    fn the_largest_angles_and_places_stay_numbers() {
        assert_eq!(hex("linear-gradient(1e308turn, #000, #fff)").shape, Shape::Linear(Direction::Angle(0.0)));
        assert_eq!(hex("linear-gradient(-1e308deg, #000, #fff)").shape, Shape::Linear(Direction::Angle((-1e308_f64).rem_euclid(360.0))));
        for unit in ["deg", "grad", "rad", "turn"] {
            let Shape::Linear(Direction::Angle(angle)) = hex(&format!("linear-gradient(1.7e308{unit}, #000, #fff)")).shape else { panic!("an angle") };
            assert!((0.0..360.0).contains(&angle), "{unit}: {angle}");
        }
        let places = hex("linear-gradient(#000 -1e308%, #888, #fff 1e308%)").stops.iter().map(|stop| stop.position).collect::<Vec<f64>>();
        assert_eq!(places, [-1e308, 0.0, 1e308]);
        let wide = hex("linear-gradient(#ff0000 -1e308%, #0000ff80 1e308%)").stops;
        let added = premultiplied(&wide, &wide);
        assert!(!added.is_empty() && added.iter().all(|one| one.position.is_finite()), "{added:?}");
        for written in ["linear-gradient(1e308turn, #000, #fff)", "linear-gradient(#000 -1e308%, #888, #fff 1e308%)", "linear-gradient(#ff0000 -1e308%, #0000ff80 1e308%)"] {
            let again = text(&read(written, |color, _| Ok::<String, ()>(color.to_owned())).expect("a gradient"));
            let drawn = drawn_from(&again).expect("its form reads back");
            assert!(drawn.iter().all(|stop| stop.position.is_finite()), "{written} as {again}");
        }
    }
}

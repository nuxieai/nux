//! One reader of the numbers a drawing is written with, by SVG's number
//! grammar, the one `svgtypes` reads: a sign, digits, a fraction and an
//! exponent, and numbers that run together with no separator between them
//! (`M0-1e400`, `1.5.5`, `1e5-2`). It decides from the digits and the
//! exponent alone, before any `f64` is made, whether a number is past
//! what the scene's 32-bit floats hold, so a number past even an `f64`
//! is read as the largest of its sign, and one too near 0 for an `f32` as
//! 0, as a browser reads it. [`read_number`] reads a whole value by it;
//! [`held_numbers`] rewrites the numbers of a value `svgtypes` reads (path
//! data, `points`, a `transform`, a `viewBox`) that are past it, and
//! copies everything else byte for byte, so `svgtypes`, which stops at a
//! number past an `f64`, reads the held number instead.

/// A number `lex` found: where it ends, and how it reads.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Lexed {
    /// Within what an `f32` holds, or near it: read by `f64` and held
    /// ([`super::held_f32`]).
    Within,
    /// Past the largest `f32`, of the sign `negative`.
    Large { negative: bool },
    /// Nonzero but too near 0 for an `f32`, which reads as 0.
    Small,
}

/// The number that starts at `at` in `bytes`, by SVG's grammar: its end
/// and how it reads. None when no number starts there.
fn lex(bytes: &[u8], at: usize) -> Option<(usize, Lexed)> {
    let digit = |i: usize| bytes.get(i).is_some_and(u8::is_ascii_digit);
    let mut i = at;
    let negative = bytes.get(i) == Some(&b'-');
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    if !(digit(i) || (bytes.get(i) == Some(&b'.') && digit(i + 1))) {
        return None;
    }
    // The first digit that is not 0, and the number's power of ten at it.
    let mut first: Option<i64> = None;
    let mut place: i64 = 0;
    while digit(i) {
        if first.is_none() && bytes[i] != b'0' {
            first = Some(place);
        }
        place += 1;
        i += 1;
    }
    // `place` is now the count of whole digits: the first nonzero whole
    // digit at index k is 10^(place - 1 - k).
    let whole = place;
    let mut power = first.map(|k| whole - 1 - k);
    if bytes.get(i) == Some(&b'.') && (digit(i + 1) || whole > 0) {
        i += 1;
        let mut fraction: i64 = 0;
        while digit(i) {
            fraction += 1;
            if power.is_none() && bytes[i] != b'0' {
                power = Some(-fraction);
            }
            i += 1;
        }
    }
    // An exponent: `e` or `E`, a sign, then digits; an `e` with no digits
    // after it is not the number's (as `1em`).
    let mut exponent: i64 = 0;
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        let minus = bytes.get(j) == Some(&b'-');
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digit(j) {
            while digit(j) {
                // Held far past any power an `f64` reaches, never wrapped.
                exponent = (exponent * 10 + i64::from(bytes[j] - b'0')).min(1 << 40);
                j += 1;
            }
            if minus {
                exponent = -exponent;
            }
            i = j;
        }
    }
    let read = match power.map(|power| power + exponent) {
        // All its digits are 0: it is 0.
        None => Lexed::Within,
        // 10^39 and past is past the largest `f32`, about 3.4e38.
        Some(power) if power >= 39 => Lexed::Large { negative },
        // Below 10^-46 is below half the least `f32`, about 1.4e-45.
        Some(power) if power <= -47 => Lexed::Small,
        Some(_) => Lexed::Within,
    };
    Some((i, read))
}

/// `text` read whole as one number, as SVG writes one (never `inf` or
/// `NaN`), held to what the scene stores: past the largest `f32` it is
/// the largest of its sign, and too near 0 it is 0. None when it is not
/// one number.
pub fn read_number(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let (end, read) = lex(bytes, 0)?;
    if end != bytes.len() {
        return None;
    }
    match read {
        Lexed::Large { negative } => Some(if negative {
            -f64::from(f32::MAX)
        } else {
            f64::from(f32::MAX)
        }),
        Lexed::Small => Some(0.0),
        Lexed::Within => text
            .parse::<f64>()
            .ok()
            .and_then(super::held_f32)
            .map(f64::from),
    }
}

/// How many numbers `text` lists, as `points` lists them: numbers apart
/// by spaces or a comma, or run together where the grammar ends one and
/// starts the next (`0-1`, `.5.5`). None when anything else is in it.
pub fn listed_numbers(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut count = 0;
    let mut at = 0;
    let mut comma = false;
    while at < bytes.len() {
        match bytes[at] {
            b' ' | b'\t' | b'\n' | b'\r' => at += 1,
            b',' if count > 0 && !comma => {
                comma = true;
                at += 1;
            }
            _ => {
                let (end, _) = lex(bytes, at)?;
                count += 1;
                comma = false;
                at = end;
            }
        }
    }
    (!comma).then_some(count)
}

/// A value whose numbers past what the scene holds are rewritten as the
/// held number ([`held_numbers`]), and where each rewrite moved what
/// follows it, to map a place in it back to the value as written.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldText {
    /// The value, every number past an `f32` written as the held one.
    pub text: String,
    /// For each rewrite, where it ends in `text` and how many bytes the
    /// value as written was longer there (less when shorter).
    moved: Vec<(usize, isize)>,
}

impl HeldText {
    /// The place in the value as written of `at`, a place in [`Self::text`]
    /// at or after the end of any rewritten number.
    pub fn written_at(&self, at: usize) -> usize {
        let shift: isize = self
            .moved
            .iter()
            .filter(|(end, _)| *end <= at)
            .map(|(_, by)| by)
            .sum();
        at.saturating_add_signed(shift)
    }
}

/// `text`, a value of numbers and the marks between them (`points`, a
/// `transform`, a `viewBox`), with each number past what the scene holds
/// rewritten: past the largest `f32` as the largest of its sign, too near
/// 0 as 0. Everything else is copied byte for byte, so a value with no
/// such number comes back as written. A space follows a rewrite where
/// what came next could run on into it. Path data goes through
/// [`held_path_numbers`], which knows an arc's flags.
pub fn held_numbers(text: &str) -> HeldText {
    held(text, false)
}

/// Path data `d` held as [`held_numbers`] holds a value, reading an arc's
/// two flags as SVG's path grammar does: each one character, `0` or `1`,
/// so flags written run together with the number after them (`A5 5 0
/// 0110 10`, as minified icons write them) are never read into it.
pub fn held_path_numbers(d: &str) -> HeldText {
    held(d, true)
}

/// The numbers of an arc command, `A` or `a`, of which the fourth and
/// fifth are its flags.
const ARC_NUMBERS: usize = 7;

fn held(text: &str, path: bool) -> HeldText {
    let bytes = text.as_bytes();
    let mut held = String::with_capacity(text.len());
    let mut moved = Vec::new();
    let mut copied = 0;
    let mut at = 0;
    // In path data: whether the command read is an arc, and how many of
    // its numbers have been read, implicit repeats included.
    let mut arc = false;
    let mut read = 0usize;
    while at < bytes.len() {
        if path {
            let byte = bytes[at];
            if byte.is_ascii_alphabetic() {
                arc = matches!(byte, b'A' | b'a');
                read = 0;
                at += 1;
                continue;
            }
            if arc && matches!(read % ARC_NUMBERS, 3 | 4) && matches!(byte, b'0' | b'1') {
                read += 1;
                at += 1;
                continue;
            }
        }
        // Each number from where it starts, as `svgtypes` reads it after a
        // command letter, a separator, a bracket or the number before it;
        // the values this is for hold no other words with digits.
        let Some((end, lexed)) = lex(bytes, at) else {
            at += 1;
            continue;
        };
        read += 1;
        let rewrite = match lexed {
            Lexed::Within => None,
            Lexed::Large { negative: true } => Some(format!("-{:e}", f64::from(f32::MAX))),
            Lexed::Large { negative: false } => Some(format!("{:e}", f64::from(f32::MAX))),
            Lexed::Small => Some("0".to_owned()),
        };
        if let Some(mut rewrite) = rewrite {
            // Kept apart from the numbers beside it, as the sign or the
            // point that ended the one before kept them apart as written.
            let joins = |byte: &u8| byte.is_ascii_digit() || matches!(byte, b'.' | b'e' | b'E');
            if at > 0 && bytes.get(at - 1).is_some_and(joins) && !rewrite.starts_with('-') {
                rewrite.insert(0, ' ');
            }
            if bytes.get(end).is_some_and(joins) {
                rewrite.push(' ');
            }
            held.push_str(&text[copied..at]);
            held.push_str(&rewrite);
            moved.push((held.len(), (end - at) as isize - rewrite.len() as isize));
            copied = end;
        }
        at = end;
    }
    held.push_str(&text[copied..]);
    HeldText { text: held, moved }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_by_their_digits_and_exponent() {
        assert_eq!(read_number("12"), Some(12.0));
        assert_eq!(read_number("-.5"), Some(-0.5));
        assert_eq!(read_number("+1e2"), Some(100.0));
        assert_eq!(read_number("1e400"), Some(f64::from(f32::MAX)));
        assert_eq!(read_number("-1e400"), Some(-f64::from(f32::MAX)));
        assert_eq!(read_number("1e39"), Some(f64::from(f32::MAX)));
        assert_eq!(read_number("0.0000e999999999999999999"), Some(0.0));
        assert_eq!(read_number("1e-400"), Some(0.0));
        assert_eq!(read_number("1e-40"), Some(f64::from(1e-40_f32)));
        for refused in ["inf", "NaN", "infinity", "", "1.5.5", "e5", "1e", "--1"] {
            assert_eq!(read_number(refused), None, "{refused}");
        }
        // An `e` with no digits after it is not the number's.
        assert_eq!(read_number("1e"), None);
    }

    #[test]
    fn numbers_past_an_f32_are_rewritten_and_nothing_else() {
        assert_eq!(
            held_numbers("M0 0 L1e400 0").text,
            "M0 0 L3.4028234663852886e38 0"
        );
        assert_eq!(
            held_numbers("M0-1e400 0").text,
            "M0-3.4028234663852886e38 0"
        );
        assert_eq!(held_numbers("M1e-400.5 2").text, "M0 .5 2");
        assert_eq!(
            held_numbers("translate(1e400,1e-400)").text,
            "translate(3.4028234663852886e38,0)"
        );
        assert_eq!(held_numbers("L5-1e-400").text, "L5 0");
        assert_eq!(held_numbers(".5.1e-400").text, ".5 0");
        let held = held_numbers("M1e400 0 X");
        assert_eq!(
            held.written_at(held.text.find('X').unwrap()),
            "M1e400 0 X".find('X').unwrap()
        );
    }

    /// Each arc of `d` as `svgtypes` reads it: its radii, rotation, flags
    /// and end.
    fn arcs(d: &str) -> Vec<(f64, f64, f64, bool, bool, f64, f64)> {
        svgtypes::PathParser::from(d)
            .filter_map(|segment| match segment.expect("the path reads") {
                svgtypes::PathSegment::EllipticalArc {
                    rx,
                    ry,
                    x_axis_rotation,
                    large_arc,
                    sweep,
                    x,
                    y,
                    ..
                } => Some((rx, ry, x_axis_rotation, large_arc, sweep, x, y)),
                _ => None,
            })
            .collect()
    }

    /// An arc's flags written run together with the number after them, as
    /// minified icons write them, are read as flags, one character each:
    /// path data with no number out of range comes back byte for byte, and
    /// a number after the flags that is in range alone is never read with
    /// them into one out of range.
    ///
    /// Oracle: `svgtypes`' reading of each `d` as written (no Chrome
    /// result was taken), which follows SVG's path grammar, where a flag
    /// is one character, `0` or `1`: `a5 5 0 0110 10` is an arc with flags
    /// 0 and 1 to 10, 10; `A8 8 0 119e37 2` one with flags 1 and 1 to
    /// 9e37, 2, a number an `f32` holds (its largest is about 3.4e38).
    #[test]
    fn an_arc_s_flags_are_never_read_into_the_number_after_them() {
        let ordinary = [
            // A circle as minified icon sets write it: two arcs, the
            // second an implicit repeat, each with its flags run on.
            "M12 2a10 10 0 100 20 10 10 0 100-20z",
            "M3 3a5 5 0 0110 10",
            "M0 0A8 8 0 111 2",
        ];
        for d in ordinary {
            let held = held_path_numbers(d);
            assert_eq!(held.text, d, "{d} comes back as written");
            assert_eq!(arcs(&held.text), arcs(d), "{d}");
        }
        assert_eq!(
            arcs("M3 3a5 5 0 0110 10"),
            [(5.0, 5.0, 0.0, false, true, 10.0, 10.0)]
        );
        assert_eq!(
            arcs("M0 0A8 8 0 111 2"),
            [(8.0, 8.0, 0.0, true, true, 1.0, 2.0)]
        );
        assert_eq!(
            arcs("M12 2a10 10 0 100 20 10 10 0 100-20z"),
            [
                (10.0, 10.0, 0.0, true, false, 0.0, 20.0),
                (10.0, 10.0, 0.0, true, false, 0.0, -20.0)
            ]
        );
        // `11` then `9e37`: read as one token, `119e37`, it would be past
        // an `f32`; read as flags, the number is 9e37, in range.
        let edge = "M0 0A8 8 0 119e37 2";
        assert_eq!(held_path_numbers(edge).text, edge);
        assert_eq!(arcs(edge), [(8.0, 8.0, 0.0, true, true, 9e37, 2.0)]);
        // Flags before a number that is out of range alone: the flags
        // kept, the number held.
        assert_eq!(
            held_path_numbers("M0 0A8 8 0 111e-50 2").text,
            "M0 0A8 8 0 11 0 2"
        );
        assert_eq!(
            arcs("M0 0A8 8 0 11 0 2"),
            [(8.0, 8.0, 0.0, true, true, 0.0, 2.0)]
        );
        assert_eq!(
            held_path_numbers("M0 0A8 8 0 011e400 2").text,
            "M0 0A8 8 0 01 3.4028234663852886e38 2"
        );
    }

    /// A small generator, the same every run.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % below
        }
    }

    /// Property: a value with no number past what an `f32` holds comes
    /// back byte for byte, whatever its commands, separators and numbers,
    /// written spaced or run together; and a value with such numbers comes
    /// back with the same count of numbers, none of them past it.
    ///
    /// Oracle: SVG's number grammar, which reads `1e38` (about a third of
    /// the largest `f32`) and `1e-40` as numbers an `f32` holds, `1e400`
    /// and `-1e39` past the largest, and `1e-400` below the least.
    #[test]
    fn values_with_no_number_past_an_f32_come_back_as_written() {
        let within = [
            "0", "12", "-4.5", ".5", "+3", "1e38", "-2.5E-3", "1e-40", "0.0", "007", "3.", "1E+5",
        ];
        let past = [
            "1e400",
            "-1e39",
            "1e-400",
            "-5e-999",
            "9e999999999999999999999",
        ];
        let between = [
            "",
            " ",
            ",",
            " , ",
            "M",
            "L",
            "c",
            "Z ",
            "translate(",
            ")",
            "\n",
            "rotate(",
        ];
        let mut random = Lcg(7);
        for round in 0..2000 {
            let with_past = round % 2 == 1;
            let mut value = String::new();
            let mut numbers = 0;
            let mut previous = "";
            for _ in 0..random.next(12) {
                value.push_str(between[random.next(between.len())]);
                let number = if with_past && random.next(3) == 0 {
                    past[random.next(past.len())]
                } else {
                    within[random.next(within.len())]
                };
                // Run together only where the grammar keeps them apart: a
                // sign starts the next number, and so does a point after a
                // number that already has its point or its exponent.
                let sign = number.starts_with(['-', '+']);
                let ended = previous.contains(['.', 'e', 'E']) && !previous.ends_with('.');
                let runs_on = match value.as_bytes().last() {
                    Some(b'.') => !sign,
                    Some(digit) if digit.is_ascii_digit() => {
                        !sign && !(number.starts_with('.') && ended)
                    }
                    _ => false,
                };
                if runs_on {
                    value.push(' ');
                }
                value.push_str(number);
                previous = number;
                numbers += 1;
            }
            let held = held_numbers(&value);
            if !past.iter().any(|past| value.contains(past)) {
                assert_eq!(held.text, value, "{value:?}");
            }
            let bytes = held.text.as_bytes();
            let (mut at, mut count) = (0, 0);
            while at < bytes.len() {
                match lex(bytes, at) {
                    Some((end, read)) => {
                        assert_eq!(
                            read,
                            Lexed::Within,
                            "{value:?} came back as {:?}",
                            held.text
                        );
                        count += 1;
                        at = end;
                    }
                    None => at += 1,
                }
            }
            assert_eq!(count, numbers, "{value:?} came back as {:?}", held.text);
        }
    }
}

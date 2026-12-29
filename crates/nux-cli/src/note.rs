//! `nux note <folder> "<what happened>"`: writes a friction note, one
//! file in the format of the friction folder's `README.md`, with what the
//! check of the folder says attached.
//!
//! A note is written while its writer is stuck, so the folder is still as
//! it was when the check stuck them: the command checks it then, as
//! `nux check` does ([`check::checked`]), and keeps nothing between runs.
//! The file is `<date>-<slug>.md` ([`name`]), the date today's in UTC and
//! the slug the sentence's first words, in the folder `--to` names or in
//! `friction` in the folder `nux` runs from, made when missing. A name
//! that is taken gets a number, `-2`, `-3` and on: no file is overwritten.
//!
//! The note's text is made by one function of what it is given ([`note`]),
//! and its name by another of today's date ([`name`]), so neither reads a
//! clock. The fields are those the README fixes, each label padded to one
//! width so the values line up, and each line of a value after its first
//! indented by that width:
//!
//! - the title and `Writing` are the sentence, on one line;
//! - `Wrote` is each line the check points at (a refusal's, a compiler
//!   fault's or a failing step's) as `file:line`, then that line marked
//!   with `>` and the lines on either side of it, numbered; when the check
//!   is clean it says so, and is left for the writer;
//! - `Got` is the check's text form, as `nux check` prints it, without its
//!   last line that names this command;
//! - `Needed`, `Rounds` and `Answer` are what `--needed`, `--rounds` and
//!   `--answer` give, or, when one is not given, a value in parentheses
//!   that says it is not filled in.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use primer_compile::{json_string, printed};
use primer_folder::{ROOT, TestRunner};

use crate::check::{
    self, Checked, PLATFORM_FLAG, ROOT_FLAG, STANDALONE_FLAG, is_flag, parse_platform_arg,
    resolve_cli_platform, twice,
};
use crate::manifest_config::TargetPlatform;
use crate::said::{self, Said};
use crate::{CLEAN, JSON, asks_help, json_asked, lossy, usage};

pub(crate) const USAGE: &str = "  nux note <folder> \"<what happened>\" [--root <name>] [--to <dir>]
           [--standalone | --platform <standalone|nuxie>]
           [--needed <text>] [--rounds <n>] [--answer <answer>] [--json]
      Checks the folder as nux check does, and writes a friction note:
      one file, <date>-<slug>.md, in the folder --to names or in
      friction where nux runs, made if missing. It holds the sentence,
      the lines the check points at and what the check said. --needed,
      --rounds and --answer (skill, message or language) fill those
      fields; a field not given is written as not filled in. No file is
      overwritten. Prints the path written, or with --json one JSON
      value with it. Exits 0 when the note is written, and 2 when the
      command itself is wrong.
";

/// The flag that names the folder the note is written in.
const TO: &str = "--to";
/// The flag that fills `Needed`.
const NEEDED: &str = "--needed";
/// The flag that fills `Rounds`.
const ROUNDS: &str = "--rounds";
/// The flag that fills `Answer`.
const ANSWER: &str = "--answer";

/// What `--answer` takes, as the README names the answers.
const ANSWERS: [&str; 3] = ["skill", "message", "language"];

/// The folder a note is written in when `--to` names none, in the folder
/// `nux` runs from.
const FRICTION: &str = "friction";

/// How many of the sentence's words make the slug.
const SLUG_WORDS: usize = 6;

/// The slug of a sentence with no letter or digit in it.
const NO_SLUG: &str = "note";

/// How many numbered names are tried before the folder is said to be full.
const MOST_NAMES: u32 = 10_000;

/// How many lines on either side of a line the check points at are shown.
const AROUND: usize = 1;

/// The width every label is padded to, `Writing: ` the longest.
const LABEL: usize = 9;

/// A field the writer did not fill in.
const NOT_FILLED: &str = "(not filled in)";
/// `Answer` not filled in, with what it takes.
const NO_ANSWER: &str = "(not filled in: skill, message or language)";
/// `Wrote` when the check is clean, and so points at nothing.
const CLEAN_CHECK: &str = "(not filled in: the check is clean, so write here the Primer that left you stuck)";

/// What a note says beyond what the check says: the sentence, and the
/// fields the flags fill, each `None` when its flag was not given.
pub(crate) struct Given {
    pub(crate) sentence: String,
    pub(crate) needed: Option<String>,
    pub(crate) rounds: Option<u32>,
    pub(crate) answer: Option<&'static str>,
}

/// What the arguments of `note` ask for.
struct Asked {
    folder: PathBuf,
    root: Option<String>,
    platform: Option<TargetPlatform>,
    json: bool,
    to: PathBuf,
    given: Given,
}

pub(crate) fn run(args: &[OsString], out: &mut dyn Write) -> i32 {
    run_with_runner(args, out, &nux_standalone_harness::StandaloneTestRunner)
}

pub(crate) fn run_with_runner(args: &[OsString], out: &mut dyn Write, runner: &dyn TestRunner) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let asked = match asked(args) {
        Ok(asked) => asked,
        Err(said) => return said::say(out, json_asked(args), &[said]),
    };
    if let Err(said) = check::ensure_folder(&asked.folder) {
        return said::say(out, asked.json, &[said]);
    }
    let config = match crate::manifest_config::load_project_config(&asked.folder) {
        Ok(cfg) => cfg,
        Err(said) => return said::say(out, asked.json, &[said]),
    };
    let catalog = match &config {
        Some(cfg) => match cfg.resolve_catalog(asked.platform) {
            Ok(catalog) => catalog,
            Err(msg) => return said::say(out, asked.json, &[Said::about_line(&said::BAD_VALUE, msg)]),
        },
        None => match asked.platform {
            Some(TargetPlatform::Standalone) => primer_folder::CatalogSpec::STANDALONE,
            Some(TargetPlatform::Nuxie) | None => primer_folder::CatalogSpec::HOSTED,
        },
    };
    let budget = config
        .as_ref()
        .map_or(primer_folder::AdmissionBudget::Mobile, |c| c.budget);
    let allow_hatches = config.as_ref().is_some_and(|c| c.host_hatches);
    let libraries = match check::load_external_libraries(&asked.folder, config.as_ref(), &[]) {
        Ok(libs) => libs,
        Err(said) => return said::say(out, asked.json, &said),
    };
    let loaded = match check::load_excluding(&asked.folder, &libraries.excluded_dirs) {
        Ok(loaded) => loaded,
        Err(said) => return said::say(out, asked.json, &said),
    };
    let host_modules: Vec<String> = config
        .as_ref()
        .map(|c| c.modules.keys().cloned().collect())
        .unwrap_or_default();
    let targets: Vec<String> = config
        .as_ref()
        .and_then(|c| c.targets.clone())
        .unwrap_or_default();
    let declared_capabilities: Option<Vec<String>> = config
        .as_ref()
        .and_then(|c| c.required_capabilities.clone());
    let root_name = asked
        .root
        .or_else(|| config.and_then(|c| c.root))
        .unwrap_or_else(|| ROOT.to_string());
    let stem = name(&utc_day(now()), &asked.given.sentence);
    let (path, mut file) = match reserve(&asked.to, &stem) {
        Ok(reserved) => reserved,
        Err(said) => return said::say(out, asked.json, &[said]),
    };
    let checked = check::compiled_with_libraries_and_runner(
        loaded,
        libraries,
        &asked.folder,
        &root_name,
        catalog,
        budget,
        allow_hatches,
        &host_modules,
        &targets,
        declared_capabilities.as_deref(),
        false,
        None,
        false,
        false,
        false,
        None,
        runner,
    );
    if let Err(error) = file.write_all(note(&asked.given, &checked).as_bytes()) {
        let _ = fs::remove_file(&path);
        return said::say(out, asked.json, &[not_written(&path, &error.to_string())]);
    }
    let shown = lossy(path.as_os_str());
    let written = if asked.json { format!("{{\"written\":{}}}\n", json_string(&shown)) } else { format!("{shown}\n") };
    let _ = out.write_all(written.as_bytes());
    CLEAN
}

/// The note's text, from what the writer gave and what the check found.
pub(crate) fn note(given: &Given, checked: &Checked) -> String {
    let mut out = format!("# {}\n\n", title(&given.sentence));
    field(&mut out, "Writing:", &[given.sentence.clone()]);
    field(&mut out, "Wrote:", &wrote(checked));
    let got: Vec<String> = checked.text().lines().map(str::to_string).collect();
    field(&mut out, "Got:", &got);
    field(&mut out, "Needed:", &[given.needed.clone().unwrap_or_else(|| NOT_FILLED.to_string())]);
    field(&mut out, "Rounds:", &[given.rounds.map_or_else(|| NOT_FILLED.to_string(), |rounds| rounds.to_string())]);
    field(&mut out, "Answer:", &[given.answer.unwrap_or(NO_ANSWER).to_string()]);
    out
}

/// The note's file name without `.md`: `day`, then the slug of `sentence`.
pub(crate) fn name(day: &str, sentence: &str) -> String {
    format!("{day}-{}", slug(sentence))
}

/// One field: its label padded to the width of every label, then its
/// first line; each line after it indented by that width, an empty line
/// left empty.
fn field(out: &mut String, label: &str, lines: &[String]) {
    let mut lines = lines.iter();
    let first = lines.next().map_or("", String::as_str);
    out.push_str(format!("{label:<LABEL$}{first}").trim_end());
    out.push('\n');
    for line in lines {
        if !line.is_empty() {
            out.push_str(&" ".repeat(LABEL));
            out.push_str(line);
        }
        out.push('\n');
    }
}

/// The lines of `Wrote`: each line the check points at, as `file:line`,
/// then the lines of its file around it, the one pointed at marked `>`.
/// A file the check did not read (a shipped library) has only its place.
fn wrote(checked: &Checked) -> Vec<String> {
    let pointed = checked.pointed();
    if pointed.is_empty() {
        return vec![CLEAN_CHECK.to_string()];
    }
    let mut out = Vec::new();
    for at in pointed {
        out.push(format!("{}:{}", printed(&at.file), at.line));
        let Some(text) = checked.file(&at.file) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let line = usize::try_from(at.line).unwrap_or(usize::MAX).max(1);
        let first = line.saturating_sub(AROUND).max(1);
        let last = line.saturating_add(AROUND).min(lines.len());
        let width = last.to_string().len();
        for number in first..=last {
            let source = number.checked_sub(1).and_then(|index| lines.get(index)).copied().unwrap_or("");
            let mark = if number == line { '>' } else { ' ' };
            out.push(format!("{mark} {number:>width$}  {}", printed(source)).trim_end().to_string());
        }
    }
    out
}

/// The title: the sentence, its first letter a capital and any full stop
/// at its end left out.
fn title(sentence: &str) -> String {
    let trimmed = sentence.trim_end_matches('.');
    let mut chars = trimmed.chars();
    chars.next().map_or_else(String::new, |first| format!("{}{}", first.to_uppercase(), chars.as_str()))
}

/// The slug: the sentence's first words of ASCII letters and digits, in
/// small letters, joined by `-`.
fn slug(sentence: &str) -> String {
    let lowered = sentence.to_ascii_lowercase();
    let words: Vec<&str> = lowered.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).take(SLUG_WORDS).collect();
    if words.is_empty() { NO_SLUG.to_string() } else { words.join("-") }
}

/// Text given on the command line as one line: every run of white space,
/// line breaks among it, one space, and any character that could steer a
/// terminal spelled out, as a refusal prints text.
fn one_line(text: &str) -> String {
    printed(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Makes the folder `to` if it is missing, and makes in it a new file
/// named `stem` and `.md`, or `stem`, a number from 2 and `.md` when that
/// is taken; never one that exists.
fn reserve(to: &Path, stem: &str) -> Result<(PathBuf, File), Said> {
    fs::create_dir_all(to).map_err(|error| not_written(to, &error.to_string()))?;
    for number in 1..=MOST_NAMES {
        let file_name = if number == 1 { format!("{stem}.md") } else { format!("{stem}-{number}.md") };
        let path = to.join(file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(not_written(&path, &error.to_string())),
        }
    }
    Err(not_written(to, &format!("every name from `{stem}.md` to `{stem}-{MOST_NAMES}.md` is taken")))
}

pub(crate) fn not_written(path: &Path, why: &str) -> Said {
    let shown = lossy(path.as_os_str());
    let message = format!("`{shown}` cannot be written: {why}");
    Said::about(&said::NOT_WRITTEN, shown, message)
}

/// The arguments of `note`: a folder, then a sentence, and the flags, each
/// at most once, in any order among them.
fn asked(args: &[OsString]) -> Result<Asked, Said> {
    let (mut folder, mut sentence, mut json): (Option<PathBuf>, Option<String>, bool) = (None, None, false);
    let (mut root, mut to, mut needed, mut rounds, mut answer): (Option<OsString>, Option<OsString>, Option<OsString>, Option<OsString>, Option<OsString>) =
        (None, None, None, None, None);
    let mut standalone_flag = false;
    let mut platform_flag: Option<TargetPlatform> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            if json {
                return Err(twice(JSON));
            }
            json = true;
            continue;
        }
        if arg == STANDALONE_FLAG {
            if standalone_flag {
                return Err(twice(STANDALONE_FLAG));
            }
            standalone_flag = true;
            continue;
        }
        if arg == PLATFORM_FLAG {
            if platform_flag.is_some() {
                return Err(twice(PLATFORM_FLAG));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => platform_flag = Some(parse_platform_arg(&lossy(value))?),
                None => {
                    return Err(Said::about_line(
                        &said::NO_VALUE,
                        format!("`{PLATFORM_FLAG}` has no platform (`standalone` or `nuxie`) after it"),
                    ));
                }
            }
            continue;
        }
        let slot = [(ROOT_FLAG, &mut root), (TO, &mut to), (NEEDED, &mut needed), (ROUNDS, &mut rounds), (ANSWER, &mut answer)]
            .into_iter()
            .find(|(flag, _)| arg == *flag);
        if let Some((flag, slot)) = slot {
            if slot.is_some() {
                return Err(twice(flag));
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => *slot = Some(value.clone()),
                None => return Err(Said::about_line(&said::NO_VALUE, format!("`{flag}` has no value after it"))),
            }
        } else if is_flag(arg) {
            return Err(Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `nux note`", lossy(arg))));
        } else if folder.is_none() {
            folder = Some(PathBuf::from(arg));
        } else if sentence.is_none() {
            sentence = Some(lossy(arg));
        } else {
            let message = format!("`{}` is written after the folder and the sentence", lossy(arg));
            return Err(Said::about_line(&said::EXTRA_ARGUMENT, message));
        }
    }
    let platform = resolve_cli_platform(standalone_flag, platform_flag)?;
    let Some(folder) = folder else {
        return Err(Said::about_line(&said::NO_FOLDER, "no folder is named".to_string()));
    };
    let Some(sentence) = sentence else {
        return Err(Said::about_line(&said::NO_SENTENCE, "no sentence follows the folder".to_string()));
    };
    let sentence = one_line(&sentence);
    if sentence.is_empty() {
        return Err(Said::about_line(&said::NO_SENTENCE, "the sentence is empty".to_string()));
    }
    let rounds = match rounds.map(|rounds| lossy(&rounds)) {
        None => None,
        Some(text) => match text.parse::<u32>() {
            Ok(rounds) if rounds >= 1 => Some(rounds),
            _ => return Err(Said::about_line(&said::BAD_VALUE, format!("`{ROUNDS}` is `{text}`, not a whole number from 1 up"))),
        },
    };
    let answer = match answer.map(|answer| lossy(&answer)) {
        None => None,
        Some(text) => match ANSWERS.iter().find(|known| **known == text) {
            Some(known) => Some(*known),
            None => return Err(Said::about_line(&said::BAD_VALUE, format!("`{ANSWER}` is `{text}`, not `skill`, `message` or `language`"))),
        },
    };
    let needed = needed.map(|needed| one_line(&lossy(&needed))).filter(|needed| !needed.is_empty());
    Ok(Asked {
        folder,
        root: root.map(|root| lossy(&root)),
        platform,
        json,
        to: to.map_or_else(|| PathBuf::from(FRICTION), PathBuf::from),
        given: Given { sentence, needed, rounds, answer },
    })
}

/// Seconds since 1970 began, in UTC, by the system clock; 0 for a clock
/// set before then.
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_secs())
}

/// The day `seconds` after 1970 began falls on, in UTC, as `YYYY-MM-DD`.
/// The days are turned into a date of the Gregorian calendar by counting
/// whole 400-year eras from 1 March of the year 0, after which each era
/// repeats.
pub fn utc_day(seconds: u64) -> String {
    // Days from 1 March of the year 0 to 1 January 1970.
    const TO_1970: u64 = 719_468;
    const ERA_DAYS: u64 = 146_097;
    let days = (seconds / 86_400).saturating_add(TO_1970);
    let era = days / ERA_DAYS;
    let of_era = days % ERA_DAYS;
    // The year of the era: every fourth year has a day more, every
    // hundredth does not, and the four-hundredth does.
    let year_of_era = of_era.saturating_sub(of_era / 1_460).saturating_add(of_era / 36_524).saturating_sub(of_era / 146_096) / 365;
    let of_year = of_era.saturating_sub(year_of_era.saturating_mul(365).saturating_add(year_of_era / 4).saturating_sub(year_of_era / 100));
    // Months counted from March, whose lengths repeat every five months.
    let month_from_march = of_year.saturating_mul(5).saturating_add(2) / 153;
    let day = of_year.saturating_sub(month_from_march.saturating_mul(153).saturating_add(2) / 5).saturating_add(1);
    let month = if month_from_march < 10 { month_from_march.saturating_add(3) } else { month_from_march.saturating_sub(9) };
    let year = era.saturating_mul(400).saturating_add(year_of_era).saturating_add(u64::from(month <= 2));
    format!("{year:04}-{month:02}-{day:02}")
}

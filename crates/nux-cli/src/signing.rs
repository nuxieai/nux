//! Ed25519 key generation, bundle signing, and offline verification
//! subcommands for `nux`:
//!
//! - `nux keygen <out.pem> [--key-id <id>] [--force] [--json]`
//! - `nux sign <bundle> [--key <path|env:VAR>] [--key-id <id>] [--append] [--signed-at <rfc3339>] [--json]`
//! - `nux verify <bundle> --public-key <key> [--public-key <key> ...] [--bundle-id <id>] [--min-version <n>] [--check-expiry] [--now <rfc3339>] [--json]`
//! - `nux verify-envelope --payload <file> --signature <file> --pin <key> [--pin <key> ...] [--json]`

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use nux_bundle_verify::{
    MAX_ARCHIVE_FILE_BYTES, MAX_KEY_ID_BYTES, MAX_MANIFEST_BYTES, MAX_SIGNATURE_BYTES,
    MAX_SIGNED_AT_BYTES, PinnedKey, PublicKey, SigningKeyPair, VerifyError, VerifyPolicy,
    is_valid_key_id, parse_rfc3339_timestamp_secs, parse_rfc3339_utc_secs, sign_archive_bundle,
    sign_directory_bundle, verify_archive_bundle, verify_directory_bundle,
    verify_manifest_signature,
};
use primer_compile::json_string;

use crate::check::{is_flag, twice};
use crate::note::not_written;
use crate::said::{self, Said};
use crate::{CLEAN, JSON, REFUSED, asks_help, json_asked, lossy, usage};

/// Default environment variable consulted by `nux sign` when `--key` is omitted.
pub const DEFAULT_SIGNING_KEY_ENV: &str = "NUX_SIGNING_KEY";

pub(crate) const KEYGEN_USAGE: &str = "  nux keygen <out.pem> [--key-id <id>] [--force] [--json]
      Generates a fresh Ed25519 signing keypair, writes the PKCS#8 PEM
      private key to <out.pem> (mode 0600 on Unix), and prints the public
      key (`nuxpub1:...`) and key id. Refuses overwriting unless --force.
      Exits 0 when written, 1 on failure, and 2 when arguments are wrong.
";

pub(crate) const SIGN_USAGE: &str = "  nux sign <bundle> [--key <path|env:VAR>] [--key-id <id>] [--append] [--signed-at <rfc3339>] [--json]
      Signs a compiled `.nux` directory or archive with Ed25519 over its
      verbatim manifest.json bytes, writing signature.json (`nux.signature.v1`).
      Reads the PKCS#8 private key from --key (file path or `env:VAR`, default
      `env:NUX_SIGNING_KEY`). With --append, adds a co-signature for rotation.
      Exits 0 when signed, 1 on failure, and 2 when arguments are wrong.
";

pub(crate) const VERIFY_USAGE: &str = "  nux verify <bundle> --public-key <key> [--public-key <key> ...]
             [--bundle-id <id>] [--min-version <n>] [--check-expiry] [--now <rfc3339>] [--json]
      Verifies a signed `.nux` directory or archive offline: strict Ed25519
      signature verification before JSON parse, policy checks, and SHA-256 +
      size checks on plan.bin and every referenced asset.
      Exits 0 when valid, 1 when verification fails, and 2 when arguments are wrong.
";

pub(crate) const VERIFY_ENVELOPE_USAGE: &str = "  nux verify-envelope --payload <file> --signature <file> --pin <key> [--pin <key> ...] [--json]
      Verifies a detached Ed25519 signature envelope (`nux.signature.v1`)
      over raw payload bytes using domain-separated `verify_strict`.
      Exits 0 when valid, 1 when verification fails, and 2 when arguments are wrong.
";

pub(crate) const KEY_FLAG: &str = "--key";
pub(crate) const KEY_ID_FLAG: &str = "--key-id";
pub(crate) const FORCE_FLAG: &str = "--force";
pub(crate) const APPEND_FLAG: &str = "--append";
pub(crate) const SIGNED_AT_FLAG: &str = "--signed-at";
pub(crate) const PUBLIC_KEY_FLAG: &str = "--public-key";
pub(crate) const PIN_FLAG: &str = "--pin";
pub(crate) const PAYLOAD_FLAG: &str = "--payload";
pub(crate) const SIGNATURE_FLAG: &str = "--signature";
pub(crate) const BUNDLE_ID_FLAG: &str = "--bundle-id";
pub(crate) const MIN_VERSION_FLAG: &str = "--min-version";
pub(crate) const CHECK_EXPIRY_FLAG: &str = "--check-expiry";
pub(crate) const NOW_FLAG: &str = "--now";
pub(crate) const OUT_SHORT_FLAG: &str = "-o";

/// Minimum Unix epoch seconds represented by a 4-digit UTC year (`0000-01-01T00:00:00Z`).
const MIN_FOUR_DIGIT_UTC_SECS: i64 = -62_167_219_200;
/// Maximum Unix epoch seconds represented by a 4-digit UTC year (`9999-12-31T23:59:59Z`).
const MAX_FOUR_DIGIT_UTC_SECS: i64 = 253_402_300_799;

/// Loads an Ed25519 PKCS#8 signing key from a file path or `env:VAR` specifier.
pub(crate) fn load_signing_key(spec: &str) -> Result<SigningKeyPair, String> {
    let raw = if let Some(var_name) = spec.strip_prefix("env:") {
        let name = var_name.trim();
        if name.is_empty() {
            return Err("environment variable name after `env:` is empty".to_owned());
        }
        std::env::var(name).map_err(|_| format!("environment variable `{name}` is not set"))?
    } else {
        fs::read_to_string(spec)
            .map_err(|error| format!("cannot read private key `{spec}`: {error}"))?
    };
    SigningKeyPair::from_pkcs8_pem_or_base64(&raw).map_err(|error| error.to_string())
}

/// Returns the current UTC time formatted as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`).
pub(crate) fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_rfc3339_utc(secs)
}

/// Returns the current Unix epoch seconds.
pub(crate) fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Formats Unix epoch seconds as RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SSZ`) using
/// Howard Hinnant's civil-from-days algorithm.
pub(crate) fn format_rfc3339_utc(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let secs_of_day = unix_secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    let z = days.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.saturating_add(era.saturating_mul(400));
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y.saturating_add(1) } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Validates a whole-second RFC 3339 timestamp (`YYYY-MM-DD[T|t]HH:MM:SS(Z|z|±HH:MM)`),
/// rejects fractional seconds, normalizes valid offsets to canonical 20-byte UTC
/// `YYYY-MM-DDTHH:MM:SSZ`, and returns `(canonical_utc, unix_secs)`.
pub(crate) fn normalize_whole_second_rfc3339_utc(raw: &str) -> Result<(String, i64), String> {
    if raw.len() > MAX_SIGNED_AT_BYTES {
        return Err(format!("timestamp `{raw}` exceeds {MAX_SIGNED_AT_BYTES} bytes"));
    }
    let bytes = raw.as_bytes();
    if bytes.len() < 20 {
        return Err(format!(
            "timestamp `{raw}` must be a whole-second RFC 3339 timestamp (e.g. `2026-12-14T08:00:00Z`)"
        ));
    }
    if bytes.get(19) == Some(&b'.') {
        return Err(format!(
            "fractional seconds are not allowed in `{raw}`; use whole-second RFC 3339 timestamps (e.g. `2026-12-14T08:00:00Z`)"
        ));
    }
    let tz = raw.get(19..).unwrap_or("");
    let valid_tz = tz == "Z" || tz == "z" || {
        let tb = tz.as_bytes();
        tb.len() == 6
            && matches!(tb.first(), Some(b'+') | Some(b'-'))
            && tb.get(3) == Some(&b':')
            && tb.get(1..3).is_some_and(|s| s.iter().all(u8::is_ascii_digit))
            && tb.get(4..6).is_some_and(|s| s.iter().all(u8::is_ascii_digit))
    };
    if !valid_tz {
        return Err(format!(
            "timestamp `{raw}` must end in `Z` or a `±HH:MM` offset with no fractional seconds"
        ));
    }
    let secs = parse_rfc3339_timestamp_secs(raw).ok_or_else(|| {
        format!("timestamp `{raw}` is not a valid whole-second RFC 3339 timestamp")
    })?;
    if !(MIN_FOUR_DIGIT_UTC_SECS..=MAX_FOUR_DIGIT_UTC_SECS).contains(&secs) {
        return Err(format!(
            "timestamp `{raw}` falls outside UTC years 0000..=9999 after offset normalization"
        ));
    }
    let canonical = format_rfc3339_utc(secs);
    if parse_rfc3339_utc_secs(&canonical) != Some(secs) {
        return Err(format!("timestamp `{raw}` could not be normalized to canonical UTC"));
    }
    Ok((canonical, secs))
}

/// Parses a positive whole duration (`<n><s|m|h|d|w>`) into seconds.
pub(crate) fn parse_duration_secs(raw: &str) -> Result<i64, String> {
    if !raw.is_ascii() || raw.len() < 2 {
        return Err(format!(
            "duration `{raw}` must be a positive integer followed by `s`, `m`, `h`, `d`, or `w` (e.g. `30d`)"
        ));
    }
    let split = raw.len().saturating_sub(1);
    let (digits, unit) = raw.split_at(split);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "duration `{raw}` must be a positive integer followed by `s`, `m`, `h`, `d`, or `w`"
        ));
    }
    let amount = digits
        .parse::<i64>()
        .map_err(|_| format!("duration `{raw}` is out of range"))?;
    if amount <= 0 {
        return Err(format!("duration `{raw}` must be greater than zero"));
    }
    let mult: i64 = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3_600,
        "d" => 86_400,
        "w" => 604_800,
        _ => {
            return Err(format!(
                "unsupported duration unit `{unit}` in `{raw}` (use `s`, `m`, `h`, `d`, or `w`)"
            ));
        }
    };
    amount
        .checked_mul(mult)
        .ok_or_else(|| format!("duration `{raw}` overflows 64-bit seconds"))
}

/// Reads `SOURCE_DATE_EPOCH` if set and returns canonical 20-byte UTC + Unix seconds.
pub(crate) fn source_date_epoch_utc() -> Result<Option<(String, i64)>, String> {
    let raw = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(val) => val,
        Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(_) => {
            return Err("`SOURCE_DATE_EPOCH` is not valid UTF-8".to_owned());
        }
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "`SOURCE_DATE_EPOCH` must be a non-negative integer Unix timestamp in seconds, not `{trimmed}`"
        ));
    }
    let secs = trimmed
        .parse::<i64>()
        .map_err(|_| format!("`SOURCE_DATE_EPOCH` value `{trimmed}` is out of range"))?;
    if secs > MAX_FOUR_DIGIT_UTC_SECS {
        return Err(format!(
            "`SOURCE_DATE_EPOCH` value `{trimmed}` exceeds year 9999 UTC"
        ));
    }
    Ok(Some((format_rfc3339_utc(secs), secs)))
}

/// Formats `unix_secs` as canonical 20-byte UTC `YYYY-MM-DDTHH:MM:SSZ` if it
/// falls within UTC years `0000..=9999`.
pub(crate) fn format_checked_rfc3339_utc(unix_secs: i64) -> Result<String, String> {
    if !(MIN_FOUR_DIGIT_UTC_SECS..=MAX_FOUR_DIGIT_UTC_SECS).contains(&unix_secs) {
        return Err(format!(
            "computed timestamp `{unix_secs}` falls outside UTC years 0000..=9999"
        ));
    }
    let canonical = format_rfc3339_utc(unix_secs);
    if parse_rfc3339_utc_secs(&canonical) != Some(unix_secs) {
        return Err("computed timestamp is not a valid canonical UTC timestamp".to_owned());
    }
    Ok(canonical)
}

/// `nux keygen <out.pem> [--key-id <id>] [--force] [--json]`
pub(crate) fn run_keygen(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = json_asked(args);
    let mut out_path: Option<PathBuf> = None;
    let mut key_id: Option<String> = None;
    let mut force = false;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            continue;
        } else if arg == FORCE_FLAG {
            if force {
                return said::say(out, json, &[twice(FORCE_FLAG)]);
            }
            force = true;
        } else if arg == KEY_ID_FLAG {
            if key_id.is_some() {
                return said::say(out, json, &[twice(KEY_ID_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => key_id = Some(lossy(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{KEY_ID_FLAG}` has no id after it"))],
                    );
                }
            }
        } else if arg == OUT_SHORT_FLAG {
            if out_path.is_some() {
                return said::say(out, json, &[twice(OUT_SHORT_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => out_path = Some(PathBuf::from(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{OUT_SHORT_FLAG}` has no path after it"))],
                    );
                }
            }
        } else if is_flag(arg) {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `nux keygen`", lossy(arg)))],
            );
        } else if out_path.is_none() {
            out_path = Some(PathBuf::from(arg));
        } else {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::EXTRA_ARGUMENT, format!("`{}` follows the output key path", lossy(arg)))],
            );
        }
    }
    let Some(out_path) = out_path else {
        return said::say(
            out,
            json,
            &[Said::about_line(&said::NO_OUT, "no output path is named for `nux keygen`".to_owned())],
        );
    };
    if out_path.exists() && !force {
        return fail_op(
            out,
            json,
            "keygen.exists",
            &format!("refusing to overwrite existing key `{}` (pass `{FORCE_FLAG}` to replace)", out_path.display()),
        );
    }
    let keypair = match SigningKeyPair::generate() {
        Ok(kp) => kp,
        Err(error) => return fail_op(out, json, "keygen.failed", &error.to_string()),
    };
    let resolved_id = key_id.unwrap_or_else(|| keypair.default_key_id());
    if !is_valid_key_id(&resolved_id) {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::BAD_VALUE,
                format!("`--key-id` must be 1..={MAX_KEY_ID_BYTES} ASCII characters matching [A-Za-z0-9_.-]"),
            )],
        );
    }
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty())
        && let Err(error) = fs::create_dir_all(parent)
    {
        return said::say(out, json, &[not_written(parent, &error.to_string())]);
    }
    if let Err(error) = write_private_key_file(&out_path, keypair.to_pkcs8_pem().as_bytes(), force) {
        if !force && error.kind() == std::io::ErrorKind::AlreadyExists {
            return fail_op(
                out,
                json,
                "keygen.exists",
                &format!("refusing to overwrite existing key `{}` (pass `{FORCE_FLAG}` to replace)", out_path.display()),
            );
        }
        return said::say(out, json, &[not_written(&out_path, &error.to_string())]);
    }

    let warning = if is_inside_git_worktree(&out_path) {
        Some("Private key path appears inside a Git worktree. Keep private keys outside version control or add to .gitignore.")
    } else {
        None
    };

    let pub_nux = keypair.public_key().to_nuxpub_string();
    let pub_b64 = keypair.public_key().to_base64();
    let spki_b64 = keypair.public_key().to_spki_base64();
    let shown = lossy(out_path.as_os_str());
    if json {
        let warn_json = match warning {
            Some(w) => json_string(w),
            None => "null".to_owned(),
        };
        let line = format!(
            "{{\"keyId\":{},\"publicKey\":{},\"publicKeyBase64\":{},\"spkiBase64\":{},\"privateKeyPath\":{},\"warning\":{warn_json}}}\n",
            json_string(&resolved_id),
            json_string(&pub_nux),
            json_string(&pub_b64),
            json_string(&spki_b64),
            json_string(&shown),
        );
        let _ = out.write_all(line.as_bytes());
    } else {
        let mut msg = format!(
            "Wrote Ed25519 private key to `{shown}`.\nKey ID:     {resolved_id}\nPublic key: {pub_nux}\n"
        );
        if let Some(w) = warning {
            msg.push_str(&format!("Warning:    {w}\n"));
        }
        let _ = out.write_all(msg.as_bytes());
    }
    CLEAN
}

/// `nux sign <bundle> [--key <path|env:VAR>] [--key-id <id>] [--append] [--signed-at <rfc3339>] [--json]`
pub(crate) fn run_sign(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = json_asked(args);
    let mut bundle: Option<PathBuf> = None;
    let mut key_spec: Option<String> = None;
    let mut key_id: Option<String> = None;
    let mut append = false;
    let mut signed_at: Option<String> = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            continue;
        } else if arg == APPEND_FLAG {
            if append {
                return said::say(out, json, &[twice(APPEND_FLAG)]);
            }
            append = true;
        } else if arg == KEY_FLAG {
            if key_spec.is_some() {
                return said::say(out, json, &[twice(KEY_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => key_spec = Some(lossy(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{KEY_FLAG}` has no key path or env:VAR after it"))],
                    );
                }
            }
        } else if arg == KEY_ID_FLAG {
            if key_id.is_some() {
                return said::say(out, json, &[twice(KEY_ID_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => key_id = Some(lossy(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{KEY_ID_FLAG}` has no id after it"))],
                    );
                }
            }
        } else if arg == SIGNED_AT_FLAG {
            if signed_at.is_some() {
                return said::say(out, json, &[twice(SIGNED_AT_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match normalize_whole_second_rfc3339_utc(&s) {
                        Ok((normalized, _)) => signed_at = Some(normalized),
                        Err(msg) => {
                            return said::say(
                                out,
                                json,
                                &[Said::about_line(&said::BAD_VALUE, format!("`{SIGNED_AT_FLAG}`: {msg}"))],
                            );
                        }
                    }
                }
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{SIGNED_AT_FLAG}` has no timestamp after it"))],
                    );
                }
            }
        } else if is_flag(arg) {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `nux sign`", lossy(arg)))],
            );
        } else if bundle.is_none() {
            bundle = Some(PathBuf::from(arg));
        } else {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::EXTRA_ARGUMENT, format!("`{}` follows the bundle path", lossy(arg)))],
            );
        }
    }
    let Some(bundle) = bundle else {
        return said::say(
            out,
            json,
            &[Said::about_line(&said::NO_FOLDER, "no bundle directory or archive is named for `nux sign`".to_owned())],
        );
    };
    let resolved_key_spec = key_spec.unwrap_or_else(|| format!("env:{DEFAULT_SIGNING_KEY_ENV}"));
    let keypair = match load_signing_key(&resolved_key_spec) {
        Ok(kp) => kp,
        Err(error) => return fail_op(out, json, "sign.key_error", &error),
    };
    let timestamp = match signed_at {
        Some(ts) => ts,
        None => match source_date_epoch_utc() {
            Ok(Some((ts, _))) => ts,
            Ok(None) => utc_now_rfc3339(),
            Err(msg) => return said::say(out, json, &[Said::about_line(&said::BAD_VALUE, msg)]),
        },
    };

    let meta = match fs::metadata(&bundle) {
        Ok(m) => m,
        Err(error) => {
            return said::say(
                out,
                json,
                &[Said::about(&said::NOT_FOUND, lossy(bundle.as_os_str()), format!("cannot access `{}`: {error}", bundle.display()))],
            );
        }
    };

    let envelope = if meta.is_dir() {
        match sign_directory_bundle(&bundle, &keypair, key_id.as_deref(), &timestamp, append) {
            Ok(env) => env,
            Err(error) => return fail_verify_error(out, json, "sign", &error),
        }
    } else if meta.is_file() {
        let bytes = match read_bounded_archive(&bundle) {
            Ok(b) => b,
            Err(error) => return fail_verify_error(out, json, "sign", &error),
        };
        let (signed_bytes, env) = match sign_archive_bundle(&bytes, &keypair, key_id.as_deref(), &timestamp, append) {
            Ok(res) => res,
            Err(error) => return fail_verify_error(out, json, "sign", &error),
        };
        if let Err(error) = write_atomic(&bundle, &signed_bytes) {
            return fail_op(out, json, "sign.io", &error);
        }
        env
    } else {
        return fail_op(out, json, "sign.not_bundle", "bundle path must be a directory or `.nux` archive file");
    };

    let shown = lossy(bundle.as_os_str());
    let resolved_id = key_id.unwrap_or_else(|| keypair.default_key_id());
    if json {
        let line = format!(
            "{{\"signed\":{},\"keyId\":{},\"manifestSha256\":{},\"signatures\":{},\"envelope\":{}}}\n",
            json_string(&shown),
            json_string(&resolved_id),
            json_string(&envelope.manifest_sha256),
            envelope.signatures.len(),
            envelope.to_canonical_json().trim_end(),
        );
        let _ = out.write_all(line.as_bytes());
    } else {
        let line = format!(
            "Signed `{shown}` with key `{resolved_id}` ({} signature(s), manifest SHA-256 {}).\n",
            envelope.signatures.len(),
            envelope.manifest_sha256,
        );
        let _ = out.write_all(line.as_bytes());
    }
    CLEAN
}

/// `nux verify <bundle> --public-key <key> [...] [--bundle-id <id>] [--min-version <n>] [--check-expiry] [--now <rfc3339>] [--json]`
pub(crate) fn run_verify(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = json_asked(args);
    let mut bundle: Option<PathBuf> = None;
    let mut raw_keys: Vec<String> = Vec::new();
    let mut bundle_id: Option<String> = None;
    let mut min_version: Option<u64> = None;
    let mut check_expiry = false;
    let mut now_secs: Option<i64> = None;

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            continue;
        } else if arg == PUBLIC_KEY_FLAG {
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => raw_keys.push(lossy(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{PUBLIC_KEY_FLAG}` has no public key after it"))],
                    );
                }
            }
        } else if arg == BUNDLE_ID_FLAG {
            if bundle_id.is_some() {
                return said::say(out, json, &[twice(BUNDLE_ID_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => bundle_id = Some(lossy(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{BUNDLE_ID_FLAG}` has no id after it"))],
                    );
                }
            }
        } else if arg == MIN_VERSION_FLAG {
            if min_version.is_some() {
                return said::say(out, json, &[twice(MIN_VERSION_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match s.parse::<u64>() {
                        Ok(n) => min_version = Some(n),
                        Err(_) => {
                            return said::say(
                                out,
                                json,
                                &[Said::about_line(&said::BAD_VALUE, format!("`{MIN_VERSION_FLAG}` expects a non-negative integer, not `{s}`"))],
                            );
                        }
                    }
                }
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{MIN_VERSION_FLAG}` has no version number after it"))],
                    );
                }
            }
        } else if arg == CHECK_EXPIRY_FLAG {
            if check_expiry {
                return said::say(out, json, &[twice(CHECK_EXPIRY_FLAG)]);
            }
            check_expiry = true;
        } else if arg == NOW_FLAG {
            if now_secs.is_some() {
                return said::say(out, json, &[twice(NOW_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => {
                    let s = lossy(value);
                    match parse_rfc3339_timestamp_secs(&s) {
                        Some(ts) => now_secs = Some(ts),
                        None => {
                            return said::say(
                                out,
                                json,
                                &[Said::about_line(&said::BAD_VALUE, format!("`{NOW_FLAG}` must be an RFC 3339 UTC timestamp, not `{s}`"))],
                            );
                        }
                    }
                }
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(&said::NO_VALUE, format!("`{NOW_FLAG}` has no timestamp after it"))],
                    );
                }
            }
        } else if is_flag(arg) {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::UNKNOWN_FLAG, format!("`{}` is not a flag of `nux verify`", lossy(arg)))],
            );
        } else if bundle.is_none() {
            bundle = Some(PathBuf::from(arg));
        } else {
            return said::say(
                out,
                json,
                &[Said::about_line(&said::EXTRA_ARGUMENT, format!("`{}` follows the bundle path", lossy(arg)))],
            );
        }
    }

    let Some(bundle) = bundle else {
        return said::say(
            out,
            json,
            &[Said::about_line(&said::NO_FOLDER, "no bundle directory or archive is named for `nux verify`".to_owned())],
        );
    };
    if raw_keys.is_empty() {
        return said::say(
            out,
            json,
            &[Said::about_line(&said::NO_VALUE, format!("`nux verify` requires at least one `{PUBLIC_KEY_FLAG} <key>`"))],
        );
    }

    let mut pinned = Vec::with_capacity(raw_keys.len());
    for raw in &raw_keys {
        match parse_pinned_key_arg(raw) {
            Ok(key) => pinned.push(key),
            Err(error) => return fail_op(out, json, "verify.invalid_key", &error),
        }
    }

    let policy = VerifyPolicy {
        expected_bundle_id: bundle_id,
        minimum_version: min_version,
        now_unix_secs: if check_expiry || now_secs.is_some() {
            Some(now_secs.unwrap_or_else(now_unix_secs))
        } else {
            None
        },
        enforce_expiration: check_expiry || now_secs.is_some(),
        ..VerifyPolicy::default()
    };

    let meta = match fs::metadata(&bundle) {
        Ok(m) => m,
        Err(error) => {
            return said::say(
                out,
                json,
                &[Said::about(&said::NOT_FOUND, lossy(bundle.as_os_str()), format!("cannot access `{}`: {error}", bundle.display()))],
            );
        }
    };

    let verified = if meta.is_dir() {
        verify_directory_bundle(&bundle, &pinned, &policy)
    } else if meta.is_file() {
        match read_bounded_archive(&bundle) {
            Ok(bytes) => verify_archive_bundle(&bytes, &pinned, &policy),
            Err(error) => Err(error),
        }
    } else {
        return fail_op(out, json, "verify.not_bundle", "bundle path must be a directory or `.nux` archive file");
    };

    match verified {
        Ok(ok) => {
            let shown = lossy(bundle.as_os_str());
            if json {
                let line = format!(
                    "{{\"verified\":true,\"bundle\":{},\"schema\":{},\"keyId\":{},\"manifestSha256\":{},\"signedAt\":{},\"verifiedFiles\":{}}}\n",
                    json_string(&shown),
                    json_string(&ok.manifest.schema),
                    json_string(&ok.signature.key_id),
                    json_string(&ok.signature.manifest_sha256),
                    json_string(&ok.signature.signed_at),
                    ok.verified_files,
                );
                let _ = out.write_all(line.as_bytes());
            } else {
                let line = format!(
                    "Verified `{shown}`: schema `{}`, key `{}`, {} file(s) intact (manifest SHA-256 {}).\n",
                    ok.manifest.schema,
                    ok.signature.key_id,
                    ok.verified_files,
                    ok.signature.manifest_sha256,
                );
                let _ = out.write_all(line.as_bytes());
            }
            CLEAN
        }
        Err(error) => fail_verify_error(out, json, "verify", &error),
    }
}

/// `nux verify-envelope --payload <file> --signature <file> --pin <key> [--pin <key> ...] [--json]`
pub(crate) fn run_verify_envelope(args: &[OsString], out: &mut dyn Write) -> i32 {
    if asks_help(args) {
        usage(out);
        return CLEAN;
    }
    let json = json_asked(args);
    let mut payload_path: Option<PathBuf> = None;
    let mut signature_path: Option<PathBuf> = None;
    let mut raw_keys: Vec<String> = Vec::new();

    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if arg == JSON {
            continue;
        } else if arg == PAYLOAD_FLAG {
            if payload_path.is_some() {
                return said::say(out, json, &[twice(PAYLOAD_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => payload_path = Some(PathBuf::from(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(
                            &said::NO_VALUE,
                            format!("`{PAYLOAD_FLAG}` has no file path after it"),
                        )],
                    );
                }
            }
        } else if arg == SIGNATURE_FLAG {
            if signature_path.is_some() {
                return said::say(out, json, &[twice(SIGNATURE_FLAG)]);
            }
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => signature_path = Some(PathBuf::from(value)),
                None => {
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(
                            &said::NO_VALUE,
                            format!("`{SIGNATURE_FLAG}` has no file path after it"),
                        )],
                    );
                }
            }
        } else if arg == PIN_FLAG || arg == PUBLIC_KEY_FLAG {
            match rest.next().filter(|value| !is_flag(value)) {
                Some(value) => raw_keys.push(lossy(value)),
                None => {
                    let flag = lossy(arg);
                    return said::say(
                        out,
                        json,
                        &[Said::about_line(
                            &said::NO_VALUE,
                            format!("`{flag}` has no public key after it"),
                        )],
                    );
                }
            }
        } else if is_flag(arg) {
            return said::say(
                out,
                json,
                &[Said::about_line(
                    &said::UNKNOWN_FLAG,
                    format!("`{}` is not a flag of `nux verify-envelope`", lossy(arg)),
                )],
            );
        } else {
            return said::say(
                out,
                json,
                &[Said::about_line(
                    &said::EXTRA_ARGUMENT,
                    format!("unexpected positional argument `{}` for `nux verify-envelope`", lossy(arg)),
                )],
            );
        }
    }

    let Some(payload_path) = payload_path else {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::NO_VALUE,
                format!("`nux verify-envelope` requires `{PAYLOAD_FLAG} <file>`"),
            )],
        );
    };
    let Some(signature_path) = signature_path else {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::NO_VALUE,
                format!("`nux verify-envelope` requires `{SIGNATURE_FLAG} <file>`"),
            )],
        );
    };
    if raw_keys.is_empty() {
        return said::say(
            out,
            json,
            &[Said::about_line(
                &said::NO_VALUE,
                format!("`nux verify-envelope` requires at least one `{PIN_FLAG} <key>`"),
            )],
        );
    }

    let mut pinned = Vec::with_capacity(raw_keys.len());
    for raw in &raw_keys {
        match parse_pinned_key_arg(raw) {
            Ok(key) => pinned.push(key),
            Err(error) => return fail_op(out, json, "verify_envelope.invalid_key", &error),
        }
    }

    let payload_bytes = match read_envelope_input(&payload_path, MAX_MANIFEST_BYTES, "payload file") {
        Ok(b) => b,
        Err(EnvelopeInputError::Io(said)) => return said::say(out, json, &[said]),
        Err(EnvelopeInputError::Verify(error)) => {
            return fail_verify_error(out, json, "verify_envelope", &error);
        }
    };
    let signature_bytes =
        match read_envelope_input(&signature_path, MAX_SIGNATURE_BYTES, "signature file") {
            Ok(b) => b,
            Err(EnvelopeInputError::Io(said)) => return said::say(out, json, &[said]),
            Err(EnvelopeInputError::Verify(error)) => {
                return fail_verify_error(out, json, "verify_envelope", &error);
            }
        };

    match verify_manifest_signature(&payload_bytes, &signature_bytes, &pinned) {
        Ok(verified) => {
            if json {
                let line = format!(
                    "{{\"verified\":true,\"keyId\":{},\"manifestSha256\":{},\"signedAt\":{}}}\n",
                    json_string(&verified.key_id),
                    json_string(&verified.manifest_sha256),
                    json_string(&verified.signed_at),
                );
                let _ = out.write_all(line.as_bytes());
            } else {
                let line = format!(
                    "Verified envelope: key `{}`, signed at `{}`, payload SHA-256 {}.\n",
                    verified.key_id, verified.signed_at, verified.manifest_sha256,
                );
                let _ = out.write_all(line.as_bytes());
            }
            CLEAN
        }
        Err(error) => fail_verify_error(out, json, "verify_envelope", &error),
    }
}

/// Parses `--public-key` arguments in any of these forms:
/// - `@/path/to/pub.pem` (file contents)
/// - `<keyId>=<nuxpub1:...|base64|hex>` (scoped to `keyId`)
/// - `<nuxpub1:...|base64|hex>` (matches any `keyId`)
fn parse_pinned_key_arg(raw: &str) -> Result<PinnedKey, String> {
    if let Some(path) = raw.strip_prefix('@') {
        let contents = fs::read_to_string(path)
            .map_err(|error| format!("cannot read public key file `{path}`: {error}"))?;
        let pk = PublicKey::parse_str(&contents).map_err(|e| e.to_string())?;
        return Ok(PinnedKey::any_id(pk));
    }
    // Check for `<keyId>=<key>` (only when `=` appears before any base64 padding
    // and the left side is not `nuxpub1:...` and contains no whitespace).
    if let Some((left, right)) = raw.split_once('=')
        && !left.starts_with("nuxpub1:")
        && is_valid_key_id(left)
        && right.len() >= 32
    {
        let pk = PublicKey::parse_str(right).map_err(|e| e.to_string())?;
        return Ok(PinnedKey::with_id(left, pk));
    }
    let pk = PublicKey::parse_str(raw).map_err(|e| e.to_string())?;
    Ok(PinnedKey::any_id(pk))
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

enum EnvelopeInputError {
    Io(Said),
    Verify(VerifyError),
}

fn read_envelope_input(
    path: &Path,
    limit: usize,
    what: &'static str,
) -> Result<Vec<u8>, EnvelopeInputError> {
    let meta = fs::metadata(path).map_err(|error| {
        let mistake = if error.kind() == std::io::ErrorKind::NotFound {
            &said::NOT_FOUND
        } else {
            &said::UNREADABLE
        };
        EnvelopeInputError::Io(Said::about(
            mistake,
            lossy(path.as_os_str()),
            format!("cannot access `{}`: {error}", path.display()),
        ))
    })?;
    if !meta.is_file() {
        return Err(EnvelopeInputError::Io(Said::about(
            &said::UNREADABLE,
            lossy(path.as_os_str()),
            format!("`{}` is not a regular file", path.display()),
        )));
    }
    if meta.len() > limit as u64 {
        return Err(EnvelopeInputError::Verify(VerifyError::LimitExceeded {
            what,
            limit: limit as u64,
            actual: meta.len(),
        }));
    }
    let file = fs::File::open(path).map_err(|error| {
        EnvelopeInputError::Io(Said::about(
            &said::UNREADABLE,
            lossy(path.as_os_str()),
            format!("cannot open `{}`: {error}", path.display()),
        ))
    })?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0).min(1024 * 1024));
    let cap = (limit as u64).saturating_add(1);
    file.take(cap).read_to_end(&mut bytes).map_err(|error| {
        EnvelopeInputError::Io(Said::about(
            &said::UNREADABLE,
            lossy(path.as_os_str()),
            format!("cannot read `{}`: {error}", path.display()),
        ))
    })?;
    if bytes.len() > limit {
        return Err(EnvelopeInputError::Verify(VerifyError::LimitExceeded {
            what,
            limit: limit as u64,
            actual: bytes.len() as u64,
        }));
    }
    Ok(bytes)
}

fn read_bounded_file(path: &Path, limit: usize, what: &'static str) -> Result<Vec<u8>, VerifyError> {
    let meta = fs::metadata(path)
        .map_err(|error| VerifyError::Io(format!("cannot stat `{}`: {error}", path.display())))?;
    if !meta.is_file() {
        return Err(VerifyError::Io(format!("`{}` is not a regular file", path.display())));
    }
    if meta.len() > limit as u64 {
        return Err(VerifyError::LimitExceeded {
            what,
            limit: limit as u64,
            actual: meta.len(),
        });
    }
    let file = fs::File::open(path)
        .map_err(|error| VerifyError::Io(format!("cannot open `{}`: {error}", path.display())))?;
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0).min(1024 * 1024));
    let cap = (limit as u64).saturating_add(1);
    file.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|error| VerifyError::Io(format!("cannot read `{}`: {error}", path.display())))?;
    if bytes.len() > limit {
        return Err(VerifyError::LimitExceeded {
            what,
            limit: limit as u64,
            actual: bytes.len() as u64,
        });
    }
    Ok(bytes)
}

fn read_bounded_archive(path: &Path) -> Result<Vec<u8>, VerifyError> {
    read_bounded_file(path, MAX_ARCHIVE_FILE_BYTES, ".nux archive file")
}

fn create_exclusive_temp_in_parent(path: &Path, private_mode: bool) -> Result<(PathBuf, fs::File), std::io::Error> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let suffix = if private_mode { ".pem" } else { "" };
    for _ in 0..64 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        // Use a bounded fixed prefix so valid long destination basenames never
        // exceed 255-byte filesystem component limits. Keep a `.pem` suffix on
        // private-key temporaries so repository `.gitignore` (`*.pem`) excludes
        // them from concurrent pooled build snapshots.
        let candidate = parent.join(format!(".nuxtmp-{pid}-{nanos}-{seq}{suffix}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        if private_mode {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "unable to allocate unique temporary file",
    ))
}

fn write_private_key_file(path: &Path, bytes: &[u8], force: bool) -> Result<(), std::io::Error> {
    if !force {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(path)?;
        return file.write_all(bytes);
    }
    let (tmp, mut file) = create_exclusive_temp_in_parent(path, true)?;
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    drop(file);
    if let Err(error) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let (tmp, mut file) = create_exclusive_temp_in_parent(path, false)
        .map_err(|error| format!("cannot create temporary file beside `{}`: {error}", path.display()))?;
    if let Err(error) = file.write_all(bytes) {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write `{}`: {error}", tmp.display()));
    }
    drop(file);
    fs::rename(&tmp, path).map_err(|error| {
        let _ = fs::remove_file(&tmp);
        format!("cannot replace `{}`: {error}", path.display())
    })
}

fn is_inside_git_worktree(path: &Path) -> bool {
    let start = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let abs = fs::canonicalize(&start).unwrap_or(start);
    let mut cursor = Some(abs.as_path());
    while let Some(dir) = cursor {
        if dir.join(".git").exists() {
            return true;
        }
        cursor = dir.parent();
    }
    false
}

pub(crate) fn fail_verify_error(out: &mut dyn Write, json: bool, prefix: &str, error: &VerifyError) -> i32 {
    let code = match error {
        VerifyError::LimitExceeded { .. } => "limit_exceeded",
        VerifyError::InvalidKey(_) => "invalid_key",
        VerifyError::InvalidSignatureEnvelope(_) => "invalid_signature_envelope",
        VerifyError::ManifestDigestMismatch { .. } => "manifest_digest_mismatch",
        VerifyError::SignatureVerificationFailed => "signature_invalid",
        VerifyError::InvalidManifest(_) => "invalid_manifest",
        VerifyError::PolicyRejected(_) => "policy_rejected",
        VerifyError::MissingFile(_) => "missing_file",
        VerifyError::FileIntegrityMismatch { .. } => "integrity_mismatch",
        VerifyError::InvalidShaderAsset { .. } => "invalid_shader_asset",
        VerifyError::InvalidArchive(_) => "invalid_archive",
        VerifyError::Io(_) => "io_error",
    };
    fail_op(out, json, &format!("{prefix}.{code}"), &error.to_string())
}

pub(crate) fn fail_op(out: &mut dyn Write, json: bool, code: &str, message: &str) -> i32 {
    if json {
        let line = format!(
            "{{\"verified\":false,\"error\":{{\"code\":{},\"message\":{}}}}}\n",
            json_string(code),
            json_string(message),
        );
        let _ = out.write_all(line.as_bytes());
    } else {
        let line = format!("error [{code}]: {message}\n");
        let _ = out.write_all(line.as_bytes());
    }
    REFUSED
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn private_temp_file_uses_pem_suffix_and_private_permissions() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "primer-cli-priv-tmp-{}",
            std::process::id()
        ));
        fs::create_dir_all(&tmp_dir).unwrap();
        let dest = tmp_dir.join("dev-signing.pem");
        let (tmp_path, file) = create_exclusive_temp_in_parent(&dest, true).unwrap();
        drop(file);
        assert_eq!(tmp_path.parent(), Some(tmp_dir.as_path()));
        assert_eq!(tmp_path.extension().and_then(|e| e.to_str()), Some("pem"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&tmp_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn normalize_whole_second_rfc3339_utc_handles_offsets_and_rejects_fractions() {
        let (utc, secs) = normalize_whole_second_rfc3339_utc("2026-12-14T00:00:00-08:00").unwrap();
        assert_eq!(utc, "2026-12-14T08:00:00Z");
        assert_eq!(parse_rfc3339_utc_secs(&utc), Some(secs));

        let (utc2, secs2) = normalize_whole_second_rfc3339_utc("2026-12-14T10:30:00+02:30").unwrap();
        assert_eq!(utc2, "2026-12-14T08:00:00Z");
        assert_eq!(secs2, secs);

        assert!(normalize_whole_second_rfc3339_utc("2026-12-14T08:00:00.500Z").is_err());
        assert!(normalize_whole_second_rfc3339_utc("2026-12-14T08:00:00.0Z").is_err());
        assert!(normalize_whole_second_rfc3339_utc("9999-12-31T23:59:59-01:00").is_err());
    }

    #[test]
    fn parse_duration_secs_validates_units_and_bounds() {
        assert_eq!(parse_duration_secs("30s").unwrap(), 30);
        assert_eq!(parse_duration_secs("15m").unwrap(), 900);
        assert_eq!(parse_duration_secs("24h").unwrap(), 86_400);
        assert_eq!(parse_duration_secs("30d").unwrap(), 2_592_000);
        assert_eq!(parse_duration_secs("2w").unwrap(), 1_209_600);
        assert!(parse_duration_secs("0s").is_err());
        assert!(parse_duration_secs("-5d").is_err());
        assert!(parse_duration_secs("10y").is_err());
        assert!(parse_duration_secs("30日").is_err());
        assert!(parse_duration_secs("").is_err());
    }
}

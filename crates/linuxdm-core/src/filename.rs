use crate::error::{LinuxDmError, Result};
use crate::models::{AppSettings, Category, FileConflictPolicy};
use percent_encoding::percent_decode_str;
use std::path::{Component, Path, PathBuf};
use url::Url;

/// Parse a `Content-Disposition` header value, prioritizing RFC 5987 `filename*=`
/// over plain `filename=`.
pub fn parse_content_disposition(header: &str) -> Option<String> {
    let mut ext_filename: Option<String> = None;
    let mut plain_filename: Option<String> = None;

    // Split on ';' respecting quoted strings
    for part in split_header_params(header) {
        let trimmed = part.trim();
        let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().to_ascii_lowercase();
        let val = raw_val.trim();

        if key == "filename*" {
            let unquoted = strip_quotes(val);
            // RFC 5987 format: charset'lang'percent-encoded-value
            if let Some(decoded) = decode_rfc5987(unquoted) {
                if !decoded.trim().is_empty() {
                    ext_filename = Some(decoded);
                }
            }
        } else if key == "filename" {
            let unquoted = strip_quotes(val);
            // Unescape backslash-escaped characters inside quoted strings
            let unescaped = unescape_quoted(unquoted);
            if !unescaped.trim().is_empty() {
                plain_filename = Some(unescaped);
            }
        }
    }

    ext_filename.or(plain_filename)
}

fn split_header_params(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut start = 0;

    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            ';' if !in_quotes => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn strip_quotes(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn unescape_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn decode_rfc5987(s: &str) -> Option<String> {
    let mut parts = s.splitn(3, '\'');
    let charset = parts.next()?.to_ascii_lowercase();
    let _lang = parts.next()?;
    let encoded = parts.next()?;
    let bytes = percent_decode_str(encoded).collect::<Vec<u8>>();
    if charset.is_empty() || charset == "utf-8" || charset == "utf8" {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else if charset == "iso-8859-1" || charset == "latin1" {
        Some(bytes.into_iter().map(|b| b as char).collect())
    } else {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Sanitize a file name coming from untrusted servers/URLs (NFR-S3, AC-7).
///
/// - Extracts only the final path segment (stripping Unix `/` and Windows `\` separators).
/// - Removes NUL and ASCII control characters (0x00..=0x1F, 0x7F).
/// - Rejects `.` and `..` as whole names, falling back to `"download"`.
/// - Ensures `../../.bashrc` becomes `.bashrc` (strictly a single filename inside `save_dir`).
/// - Caps length to 240 bytes while preserving extension where possible.
pub fn sanitize_filename(raw: &str) -> String {
    // Take only the last segment after '/' or '\'
    let basename = raw
        .rsplit(['/', '\\'])
        .find(|seg| !seg.is_empty() && *seg != "." && *seg != "..")
        .unwrap_or("download");

    // Strip control characters and null bytes
    let cleaned: String = basename
        .chars()
        .filter(|c| !c.is_control() && *c != '\0' && *c != '/' && *c != '\\')
        .collect();

    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "download".to_string();
    }

    // Also guard against any remaining ".." segments or invalid names
    if trimmed.contains('/') || trimmed.contains('\\') {
        return "download".to_string();
    }

    #[cfg(windows)]
    let normalized = sanitize_windows_filename(trimmed);
    #[cfg(not(windows))]
    let normalized = trimmed.to_string();

    truncate_utf8_preserving_ext(&normalized, 240)
}

/// Normalize a single filename segment so it is valid on Windows NTFS/FAT filesystems:
/// replaces `<>:"|?*`, trims trailing dots/spaces, and avoids reserved DOS device names.
pub fn sanitize_windows_filename(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            other => other,
        })
        .collect();
    while out.ends_with(['.', ' ']) {
        out.pop();
    }
    if out.is_empty() || out == "." || out == ".." {
        return "download".to_string();
    }
    let stem = out.split('.').next().unwrap_or(&out);
    let upper = stem.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        out.insert(0, '_');
    }
    out
}

fn truncate_utf8_preserving_ext(name: &str, max_bytes: usize) -> String {
    if name.len() <= max_bytes {
        return name.to_string();
    }

    if let Some(dot_idx) = name.rfind('.') {
        let ext = &name[dot_idx..];
        if dot_idx > 0 && ext.len() <= 32 && ext.len() < max_bytes {
            let stem_budget = max_bytes - ext.len();
            let mut stem_end = stem_budget.min(dot_idx);
            while stem_end > 0 && !name.is_char_boundary(stem_end) {
                stem_end -= 1;
            }
            return format!("{}{}", &name[..stem_end], ext);
        }
    }

    let mut end = max_bytes;
    while end > 0 && !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].to_string()
}

/// Derive a fallback filename from a URL path.
pub fn filename_from_url(raw_url: &str) -> String {
    if let Ok(parsed) = Url::parse(raw_url) {
        if let Some(segments) = parsed.path_segments() {
            if let Some(last) = segments.rev().find(|s| !s.is_empty()) {
                let decoded = percent_decode_str(last).decode_utf8_lossy();
                let sanitized = sanitize_filename(&decoded);
                if sanitized != "download" {
                    return sanitized;
                }
            }
        }
        if let Some(host) = parsed.host_str() {
            return sanitize_filename(&format!("{host}.html"));
        }
    }
    "download".to_string()
}

/// Ensure that `save_dir.join(file_name)` cannot escape `save_dir` (NFR-S3).
pub fn safe_destination_path(save_dir: &Path, raw_file_name: &str) -> Result<PathBuf> {
    let sanitized = sanitize_filename(raw_file_name);
    let candidate = Path::new(&sanitized);

    // Must be a single Normal component (never RootDir, ParentDir, CurDir, Prefix)
    let mut comps = candidate.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err(LinuxDmError::PathTraversal(raw_file_name.to_string())),
    }

    let joined = save_dir.join(&sanitized);
    if joined.parent() != Some(save_dir) {
        return Err(LinuxDmError::PathTraversal(raw_file_name.to_string()));
    }
    Ok(joined)
}

/// Resolve an existing file conflict according to `FileConflictPolicy`.
/// Returns the final chosen sanitized filename (not full path).
pub fn resolve_filename_conflict(
    save_dir: &Path,
    raw_file_name: &str,
    policy: FileConflictPolicy,
) -> Result<String> {
    let base_name = sanitize_filename(raw_file_name);
    let dest = safe_destination_path(save_dir, &base_name)?;
    let part = save_dir.join(format!("{base_name}.part"));

    if !dest.exists() && !part.exists() {
        return Ok(base_name);
    }

    match policy {
        FileConflictPolicy::Overwrite => Ok(base_name),
        FileConflictPolicy::Ask => Err(LinuxDmError::FileAlreadyExists(
            dest.to_string_lossy().to_string(),
        )),
        FileConflictPolicy::Rename => {
            let (stem, ext) = split_stem_ext(&base_name);
            for n in 1..=9999u32 {
                let candidate = if ext.is_empty() {
                    format!("{stem} ({n})")
                } else {
                    format!("{stem} ({n}).{ext}")
                };
                let c_dest = save_dir.join(&candidate);
                let c_part = save_dir.join(format!("{candidate}.part"));
                if !c_dest.exists() && !c_part.exists() {
                    return Ok(candidate);
                }
            }
            Err(LinuxDmError::Internal(
                "Could not find unique filename after 9999 attempts".into(),
            ))
        }
    }
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    // Handle dotfiles like ".bashrc" cleanly
    if let Some(dot) = name.rfind('.') {
        if dot > 0 {
            // Preserve compound archive extensions like .tar.gz, .tar.xz
            let ext = &name[dot + 1..];
            let stem = &name[..dot];
            if let Some(inner_stem) = stem.strip_suffix(".tar") {
                if !inner_stem.is_empty() {
                    return (inner_stem, &name[inner_stem.len() + 1..]);
                }
            }
            return (stem, ext);
        }
    }
    (name, "")
}

/// Classify a file into a Category and target save directory using `AppSettings`.
pub fn classify_file(file_name: &str, settings: &AppSettings) -> (Category, String) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if !ext.is_empty() {
        for rule in &settings.category_rules {
            if rule.extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext)) {
                return (rule.category, rule.folder.clone());
            }
        }
    }

    let other_dir = settings
        .category_rules
        .iter()
        .find(|r| r.category == Category::Other)
        .map(|r| r.folder.clone())
        .unwrap_or_else(|| settings.default_save_dir.clone());

    (Category::Other, other_dir)
}

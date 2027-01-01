//! Per-document controls. NSH edits LF text without a BOM. Keep the disk
//! representation in FileEntry so save, diffs and local history agree.
use super::{FileEntry, GroupId, IdeState, focused_group, state};
use nsh_core::prelude::*;
use open_deveco_core::{FileEncoding, LanguageId};
use std::{collections::HashMap, path::PathBuf};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    #[default]
    Lf,
    Crlf,
    Cr,
}
impl Ending {
    pub(crate) const ALL: [Self; 3] = [Self::Lf, Self::Crlf, Self::Cr];
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::Crlf => "CRLF",
            Self::Cr => "CR",
        }
    }
    fn detect(text: &str) -> Self {
        match text.find(['\r', '\n']).map(|i| &text[i..]) {
            Some(s) if s.starts_with("\r\n") => Self::Crlf,
            Some(s) if s.starts_with('\r') => Self::Cr,
            _ => Self::Lf,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Options {
    ending: Option<Ending>,
    bom: Option<bool>,
    encoding: Option<FileEncoding>,
    /// Encoding currently on disk while `encoding` selects a pending conversion.
    persisted_encoding: Option<FileEncoding>,
    /// Encoding of the bytes last read from or written to disk. Difference from
    /// the effective target after a rule change is pending until the next save.
    disk_encoding: Option<FileEncoding>,
    /// The document was clean when the pending encoding conversion began, and
    /// no text change has happened since.
    encoding_only_dirty: bool,
    indent: Option<(u32, bool)>,
    locked: bool,
    pub(super) language: Option<open_deveco_core::LanguageId>,
}
pub(super) type Formats = HashMap<PathBuf, Options>;

fn file(s: &IdeState, group: impl Into<GroupId>) -> Option<&FileEntry> {
    s.pane_index(group).and_then(|i| s.files.get(i))
}
pub(crate) fn is_text(path: &std::path::Path) -> bool {
    !super::analysis::is_package(path)
        && open_deveco_core::MediaKind::from_path(path) != Some(open_deveco_core::MediaKind::Raster)
}
pub(crate) fn active_is_text() -> bool {
    state().with(|s| file(s, s.groups.focused).is_some_and(|f| is_text(&f.full_path)))
}
fn options(s: &IdeState, f: &FileEntry) -> Options {
    s.formats.get(&f.full_path).copied().unwrap_or_default()
}
fn edit(apply: impl FnOnce(&mut Options)) {
    state().update(|s| {
        if let Some(path) = file(s, s.groups.focused)
            .filter(|f| is_text(&f.full_path) && !super::tree_view::readonly(s, &f.full_path))
            .map(|f| f.full_path.clone())
        {
            apply(s.formats.entry(path).or_default());
        }
    });
}

pub(crate) fn display(text: SharedString) -> SharedString {
    let body = text.strip_prefix('\u{feff}').unwrap_or(&text);
    if body.contains('\r') {
        body.replace("\r\n", "\n").replace('\r', "\n").into()
    } else if body.len() != text.len() {
        body.to_owned().into()
    } else {
        text
    }
}

pub(super) fn encode(s: &IdeState, f: &FileEntry, next: SharedString) -> SharedString {
    let old = f.content.as_deref().unwrap_or("");
    let opts = options(s, f);
    let ending = opts.ending.unwrap_or_else(|| Ending::detect(old));
    let bom = effective_encoding(s, f) == FileEncoding::Utf8Bom;
    let normalized = display(next);
    let text = match ending {
        Ending::Lf => normalized,
        Ending::Crlf => normalized.replace('\n', "\r\n").into(),
        Ending::Cr => normalized.replace('\n', "\r").into(),
    };
    if bom {
        format!("\u{feff}{text}").into()
    } else {
        text
    }
}
fn editorconfig_for(s: &IdeState, f: &FileEntry) -> open_deveco_core::EditorConfigOptions {
    let root = &s.project.root;
    if !s.preferences.editor_options.editorconfig
        || root.as_os_str().is_empty()
        || !is_text(&f.full_path)
    {
        return open_deveco_core::EditorConfigOptions::default();
    }
    crate::services::app_services()
        .project
        .editorconfig_for_file(root, &f.full_path)
}

/// Normalize user-entered encoding rule paths to forward slashes and fold the
/// Windows drive letter so absolute rules compare consistently with paths.
fn normalize_slashes(raw: &str) -> String {
    let mut normalized = raw.replace('\\', "/");
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let mut chars = normalized.chars();
        if let Some(first) = chars.next() {
            normalized = format!("{}{}", first.to_ascii_uppercase(), chars.as_str());
        }
    }
    normalized
}

/// Clean a project-relative path or rule. Parent traversal cannot be resolved
/// safely against a project root, so such rules and paths never match.
fn clean_relative(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn is_absolute_pattern(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    pattern.starts_with('/')
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'/')
}

fn has_wildcard(pattern: &str) -> bool {
    pattern.contains(['*', '?'])
}

fn glob_matches(pattern: &str, candidate: &str) -> bool {
    globset::GlobBuilder::new(pattern)
        .literal_separator(false)
        .build()
        .is_ok_and(|glob| glob.compile_matcher().is_match(candidate))
}

/// Match a `*.suffix` pattern against the complete file name suffix. Multi-segment
/// suffixes such as `*.d.ts` therefore only match files ending in `.d.ts`.
fn matches_wildcard_suffix(suffix: &str, path: &std::path::Path) -> bool {
    if suffix.is_empty() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.as_bytes();
    let suffix = suffix.as_bytes();
    let Some(dot) = name.len().checked_sub(suffix.len() + 1) else {
        return false;
    };
    // Require a non-empty file stem before the dot-prefixed suffix.
    dot > 0 && name[dot] == b'.' && name[dot + 1..].eq_ignore_ascii_case(suffix)
}

/// Match a file path or a directory prefix from the project root (or from the
/// filesystem root for absolute rules). A trailing slash is accepted.
fn matches_path_or_dir(candidate: &str, pattern: &str) -> bool {
    let base = pattern.trim_end_matches('/');
    if base.is_empty() {
        return candidate.starts_with('/');
    }
    candidate == base
        || candidate
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Normalize an encoding rule pattern into the key used to decide whether two
/// rules match the same paths. It mirrors [`encoding_rule_for`]: surrounding
/// whitespace, slash direction and drive-letter case are normalized, and
/// relative rules drop `./`, duplicate slashes and trailing slashes. Empty
/// patterns and relative rules that escape the project root never match and
/// have no key.
pub(crate) fn normalized_encoding_pattern(pattern: &str) -> Option<String> {
    let normalized = normalize_slashes(pattern.trim());
    if normalized.is_empty() {
        return None;
    }
    if !is_absolute_pattern(&normalized) {
        return clean_relative(&normalized);
    }
    if has_wildcard(&normalized) {
        return Some(normalized);
    }
    let base = normalized.trim_end_matches('/');
    Some(if base.is_empty() {
        "/".to_owned()
    } else {
        base.to_owned()
    })
}

/// A later encoding rule that can never take effect because an earlier rule
/// maps the same normalized pattern to a different encoding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EncodingRuleConflict {
    /// Index of the earlier rule that wins for the shared pattern.
    pub(crate) earlier: usize,
    /// Normalized pattern shared by both rules.
    pub(crate) pattern: String,
    /// Target encoding of the winning earlier rule.
    pub(crate) earlier_encoding: FileEncoding,
}

/// Find later rules whose normalized pattern is already mapped to a different
/// encoding by an earlier rule. Rules with identical patterns and targets are
/// redundant but harmless, and distinct patterns keep their ordering.
pub(crate) fn encoding_rule_conflicts(
    rules: &[open_deveco_core::model::FileEncodingRule],
) -> Vec<Option<EncodingRuleConflict>> {
    let mut first: HashMap<String, (usize, FileEncoding)> = HashMap::new();
    let mut conflicts = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        let Some(pattern) = normalized_encoding_pattern(&rule.pattern) else {
            conflicts.push(None);
            continue;
        };
        match first.get(&pattern) {
            Some(&(earlier, earlier_encoding)) if earlier_encoding != rule.encoding => {
                conflicts.push(Some(EncodingRuleConflict {
                    earlier,
                    pattern,
                    earlier_encoding,
                }));
            }
            Some(_) => conflicts.push(None),
            None => {
                first.insert(pattern, (index, rule.encoding));
                conflicts.push(None);
            }
        }
    }
    conflicts
}

/// Apply the first matching encoding rule. Relative rules only match paths
/// under the project root, as exact paths or directory prefixes; leading `./`,
/// trailing slashes and slash direction are normalized. Absolute rules match
/// the full path. Explicit wildcards (`*.ext`, `*.d.ts`, `*`, `?`) keep
/// matching across nested directories, including multi-segment suffixes.
pub(crate) fn encoding_rule_for(
    rules: &[open_deveco_core::model::FileEncodingRule],
    root: &std::path::Path,
    path: &std::path::Path,
) -> Option<FileEncoding> {
    let full = normalize_slashes(&path.to_string_lossy());
    let relative = (!root.as_os_str().is_empty())
        .then(|| path.strip_prefix(root).ok())
        .flatten()
        .and_then(|relative| clean_relative(&normalize_slashes(&relative.to_string_lossy())));
    for rule in rules {
        let pattern = normalize_slashes(rule.pattern.trim());
        if pattern.is_empty() {
            continue;
        }
        let absolute = is_absolute_pattern(&pattern);
        let pattern = if absolute {
            pattern
        } else {
            let Some(cleaned) = clean_relative(&pattern) else {
                continue;
            };
            cleaned
        };
        let candidate = if absolute {
            full.as_str()
        } else {
            let Some(relative) = relative.as_deref() else {
                continue;
            };
            relative
        };
        let matched = if !absolute
            && let Some(suffix) = pattern.strip_prefix("*.")
            && !suffix.is_empty()
            && !suffix.contains(['/', '*', '?', '[', '{'])
        {
            matches_wildcard_suffix(suffix, path)
        } else if has_wildcard(&pattern) {
            glob_matches(&pattern, candidate)
        } else {
            matches_path_or_dir(candidate, &pattern)
        };
        if matched {
            return Some(rule.encoding);
        }
    }
    None
}

pub(crate) fn ending() -> Ending {
    state().with(|s| {
        file(s, s.groups.focused)
            .map(|f| {
                options(s, f)
                    .ending
                    .or_else(|| {
                        editorconfig_for(s, f).end_of_line.map(|eol| match eol {
                            open_deveco_core::EndOfLine::Lf => Ending::Lf,
                            open_deveco_core::EndOfLine::Crlf => Ending::Crlf,
                            open_deveco_core::EndOfLine::Cr => Ending::Cr,
                        })
                    })
                    .unwrap_or_else(|| Ending::detect(f.content.as_deref().unwrap_or("")))
            })
            .unwrap_or_default()
    })
}
pub(crate) fn ending_overridden() -> bool {
    state().with(|s| file(s, s.groups.focused).is_some_and(|f| options(s, f).ending.is_some()))
}
/// Which BOM operations are valid for an encoding. UTF-8 can add or remove a
/// UTF-8 BOM, UTF-16 always writes its byte order mark, and legacy encodings
/// have no BOM representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BomState {
    Optional { present: bool },
    Intrinsic,
    Unsupported,
}

pub(crate) fn bom_state_for(encoding: FileEncoding) -> BomState {
    match encoding {
        FileEncoding::Utf8 => BomState::Optional { present: false },
        FileEncoding::Utf8Bom => BomState::Optional { present: true },
        FileEncoding::Utf16Le | FileEncoding::Utf16Be => BomState::Intrinsic,
        FileEncoding::Gbk | FileEncoding::Gb18030 | FileEncoding::Iso88591 => BomState::Unsupported,
    }
}

pub(crate) fn bom_state() -> BomState {
    bom_state_for(encoding())
}

/// Encoding target for a UTF-8 BOM toggle. Other encodings must never switch
/// encoding implicitly through a BOM action.
pub(crate) fn bom_toggle_target(encoding: FileEncoding) -> Option<FileEncoding> {
    match encoding {
        FileEncoding::Utf8 => Some(FileEncoding::Utf8Bom),
        FileEncoding::Utf8Bom => Some(FileEncoding::Utf8),
        _ => None,
    }
}

/// Whether the current encoding writes a byte order mark (UTF-8 BOM or the
/// intrinsic UTF-16 byte order mark).
#[cfg(test)]
pub(crate) fn bom() -> bool {
    state().with(|s| {
        file(s, s.groups.focused).is_some_and(|f| {
            matches!(
                effective_encoding(s, f),
                FileEncoding::Utf8Bom | FileEncoding::Utf16Le | FileEncoding::Utf16Be
            )
        })
    })
}
pub(crate) fn detect_encoding(bytes: &[u8]) -> FileEncoding {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return FileEncoding::Utf8Bom;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return FileEncoding::Utf16Le;
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return FileEncoding::Utf16Be;
    }
    if std::str::from_utf8(bytes).is_ok() {
        return FileEncoding::Utf8;
    }
    let (_, _, had_errors) = encoding_rs::GB18030.decode(bytes);
    if !had_errors {
        FileEncoding::Gb18030
    } else {
        FileEncoding::Iso88591
    }
}
pub(crate) fn decode_bytes(bytes: &[u8], encoding: FileEncoding) -> String {
    match encoding {
        FileEncoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        FileEncoding::Utf8Bom => {
            let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            format!("\u{feff}{}", String::from_utf8_lossy(body))
        }
        FileEncoding::Gbk => encoding_rs::GBK.decode(bytes).0.into_owned(),
        FileEncoding::Gb18030 => encoding_rs::GB18030.decode(bytes).0.into_owned(),
        FileEncoding::Utf16Le => {
            let body = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            encoding_rs::UTF_16LE
                .decode_without_bom_handling(body)
                .0
                .into_owned()
        }
        FileEncoding::Utf16Be => {
            let body = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
            encoding_rs::UTF_16BE
                .decode_without_bom_handling(body)
                .0
                .into_owned()
        }
        FileEncoding::Iso88591 => bytes.iter().map(|&b| b as char).collect(),
    }
}

/// Read a text document from disk using the encoding that applies to it.
pub(crate) fn read_text_with_encoding(
    project: &dyn open_deveco_core::ProjectService,
    encoding: FileEncoding,
    path: &std::path::Path,
) -> open_deveco_core::CoreResult<String> {
    if encoding == FileEncoding::Utf8 {
        project.read_project_file(path)
    } else if encoding == FileEncoding::Utf8Bom {
        project.read_project_file(path).map(|text| {
            if text.starts_with('\u{feff}') {
                text
            } else {
                format!("\u{feff}{text}")
            }
        })
    } else {
        project
            .read_project_file_bytes(path)
            .map(|bytes| decode_bytes(&bytes, encoding))
            .map_err(|err| open_deveco_core::CoreError::Internal(err.to_string()))
    }
}

/// Normalize a UTF-8 snapshot to the BOM state of the effective encoding.
pub(crate) fn normalize_for_disk(text: &str, encoding: FileEncoding) -> Option<SharedString> {
    match encoding {
        FileEncoding::Utf8 => text
            .strip_prefix('\u{feff}')
            .map(|body| body.to_owned().into()),
        FileEncoding::Utf8Bom if !text.starts_with('\u{feff}') => {
            Some(format!("\u{feff}{text}").into())
        }
        _ => None,
    }
}

/// One malformed byte sequence that a lossy decode replaced with U+FFFD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InvalidBytes {
    /// Byte offset in the original file where the malformed sequence starts.
    pub(crate) offset: usize,
    /// The bytes of the malformed sequence.
    pub(crate) bytes: Vec<u8>,
}

/// Replacement loss discovered while decoding file bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodeLoss {
    /// Number of replacement characters the lossy decode inserted.
    pub(crate) replacements: usize,
    /// Malformed sequences in file order.
    pub(crate) invalid: Vec<InvalidBytes>,
}

impl DecodeLoss {
    pub(crate) fn display_detail(&self, limit: usize) -> String {
        let mut parts: Vec<String> = self
            .invalid
            .iter()
            .take(limit)
            .map(|entry| {
                let bytes = entry
                    .bytes
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("0x{:06X}: {bytes}", entry.offset)
            })
            .collect();
        if self.invalid.len() > limit {
            parts.push(format!("+{}", self.invalid.len() - limit));
        }
        parts.join(", ")
    }
}

fn decode_utf8_lossy_tracked(
    bytes: &[u8],
    base_offset: usize,
    prefix: Option<&str>,
) -> (String, Option<DecodeLoss>) {
    let mut text = String::with_capacity(bytes.len() + prefix.map_or(0, str::len));
    if let Some(prefix) = prefix {
        text.push_str(prefix);
    }
    let mut invalid = Vec::new();
    let mut rest = bytes;
    let mut offset = base_offset;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                text.push_str(valid);
                break;
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                let valid = std::str::from_utf8(&rest[..valid_up_to])
                    .expect("valid_up_to bounds a valid UTF-8 prefix");
                text.push_str(valid);
                let bad_len = error.error_len().unwrap_or(rest.len() - valid_up_to);
                let start = offset + valid_up_to;
                let end = start + bad_len;
                invalid.push(InvalidBytes {
                    offset: start,
                    bytes: rest[valid_up_to..valid_up_to + bad_len].to_vec(),
                });
                text.push('\u{fffd}');
                offset = end;
                rest = &rest[valid_up_to + bad_len..];
            }
        }
    }
    let loss = (!invalid.is_empty()).then_some(DecodeLoss {
        replacements: invalid.len(),
        invalid,
    });
    (text, loss)
}

fn decode_with_replacement_tracked(
    body: &[u8],
    encoding: &'static encoding_rs::Encoding,
    base_offset: usize,
    prefix: Option<&str>,
) -> (String, Option<DecodeLoss>) {
    let mut decoder = encoding.new_decoder_without_bom_handling();
    let mut text =
        String::with_capacity(prefix.map_or(0, str::len) + body.len().saturating_mul(3) + 16);
    if let Some(prefix) = prefix {
        text.push_str(prefix);
    }
    let mut invalid = Vec::new();
    let mut pos = 0usize;
    loop {
        let (result, read) =
            decoder.decode_to_string_without_replacement(&body[pos..], &mut text, true);
        let consumed = pos + read;
        match result {
            encoding_rs::DecoderResult::InputEmpty => {
                debug_assert_eq!(consumed, body.len());
                break;
            }
            encoding_rs::DecoderResult::OutputFull => {
                text.reserve(body.len().saturating_sub(pos).saturating_mul(3) + 16);
                pos = consumed;
            }
            encoding_rs::DecoderResult::Malformed(malformed_len, after_len) => {
                let malformed_len = malformed_len as usize;
                let after_len = after_len as usize;
                let end = consumed.saturating_sub(after_len).min(body.len());
                let start = end.saturating_sub(malformed_len);
                invalid.push(InvalidBytes {
                    offset: base_offset + start,
                    bytes: body[start..end].to_vec(),
                });
                text.push('\u{fffd}');
                pos = consumed;
            }
        }
    }
    let loss = (!invalid.is_empty()).then_some(DecodeLoss {
        replacements: invalid.len(),
        invalid,
    });
    (text, loss)
}

/// Decode like [`decode_bytes`] while recording malformed sequences that
/// would be replaced with U+FFFD.
pub(crate) fn decode_bytes_checked(
    bytes: &[u8],
    encoding: FileEncoding,
) -> (String, Option<DecodeLoss>) {
    match encoding {
        FileEncoding::Utf8 => decode_utf8_lossy_tracked(bytes, 0, None),
        FileEncoding::Utf8Bom => {
            let (body, base) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
                Some(body) => (body, 3),
                None => (bytes, 0),
            };
            decode_utf8_lossy_tracked(body, base, Some("\u{feff}"))
        }
        FileEncoding::Gbk | FileEncoding::Gb18030 => {
            let encoding = match encoding {
                FileEncoding::Gbk => encoding_rs::GBK,
                _ => encoding_rs::GB18030,
            };
            match encoding_rs::Encoding::for_bom(bytes) {
                Some((actual, bom_len)) => {
                    decode_with_replacement_tracked(&bytes[bom_len..], actual, bom_len, None)
                }
                None => decode_with_replacement_tracked(bytes, encoding, 0, None),
            }
        }
        FileEncoding::Utf16Le => match bytes.strip_prefix(&[0xFF, 0xFE]) {
            Some(body) => decode_with_replacement_tracked(body, encoding_rs::UTF_16LE, 2, None),
            None => decode_with_replacement_tracked(bytes, encoding_rs::UTF_16LE, 0, None),
        },
        FileEncoding::Utf16Be => match bytes.strip_prefix(&[0xFE, 0xFF]) {
            Some(body) => decode_with_replacement_tracked(body, encoding_rs::UTF_16BE, 2, None),
            None => decode_with_replacement_tracked(bytes, encoding_rs::UTF_16BE, 0, None),
        },
        FileEncoding::Iso88591 => (bytes.iter().map(|&b| b as char).collect(), None),
    }
}

/// Characters in a document that the selected encoding cannot represent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Unencodable {
    /// Distinct characters in first-appearance order with occurrence counts.
    pub(crate) chars: Vec<(char, usize)>,
    /// Total number of characters that cannot be encoded.
    pub(crate) total: usize,
}

impl Unencodable {
    pub(crate) fn display_list(&self, limit: usize) -> String {
        let mut parts: Vec<String> = self
            .chars
            .iter()
            .take(limit)
            .map(|(ch, count)| format!("{} (U+{:04X}) ×{count}", ch.escape_debug(), *ch as u32))
            .collect();
        if self.chars.len() > limit {
            parts.push(format!("+{}", self.chars.len() - limit));
        }
        parts.join(", ")
    }
}

#[derive(Default)]
struct UnencodableBuilder {
    chars: Vec<(char, usize)>,
    total: usize,
}

impl UnencodableBuilder {
    fn push(&mut self, ch: char) {
        self.total += 1;
        if let Some((_, count)) = self.chars.iter_mut().find(|(c, _)| *c == ch) {
            *count += 1;
        } else {
            self.chars.push((ch, 1));
        }
    }

    fn finish(self) -> Option<Unencodable> {
        (self.total > 0).then_some(Unencodable {
            chars: self.chars,
            total: self.total,
        })
    }
}

/// Encode `text` without substituting replacement characters. Returns the
/// offending characters instead of writing a lossy file.
pub(crate) fn encode_bytes(text: &str, encoding: FileEncoding) -> Result<Vec<u8>, Unencodable> {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    match encoding {
        FileEncoding::Utf8 => Ok(body.as_bytes().to_vec()),
        FileEncoding::Utf8Bom => {
            let mut out = Vec::with_capacity(body.len() + 3);
            out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            out.extend_from_slice(body.as_bytes());
            Ok(out)
        }
        FileEncoding::Gbk => encode_legacy(body, encoding_rs::GBK),
        FileEncoding::Gb18030 => encode_legacy(body, encoding_rs::GB18030),
        FileEncoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for unit in body.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            Ok(out)
        }
        FileEncoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for unit in body.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            Ok(out)
        }
        FileEncoding::Iso88591 => {
            let mut out = Vec::with_capacity(body.len());
            let mut bad = UnencodableBuilder::default();
            for ch in body.chars() {
                if (ch as u32) <= 0xFF {
                    out.push(ch as u8);
                } else {
                    bad.push(ch);
                }
            }
            match bad.finish() {
                Some(problem) => Err(problem),
                None => Ok(out),
            }
        }
    }
}
/// Resolve the encoding a document will use for its next save. A manual
/// single-file override wins over per-file encoding rules; otherwise the
/// first matching rule applies, falling back to the UTF-8 BOM state of the
/// buffer. This is also the encoding shown in the status bar and encoding
/// menu, including while a conversion is still pending its save.
fn resolve_encoding(
    rules: &[open_deveco_core::model::FileEncodingRule],
    root: &std::path::Path,
    path: &std::path::Path,
    opts: Options,
    content: Option<&str>,
) -> FileEncoding {
    if let Some(encoding) = opts.encoding {
        return encoding;
    }
    if let Some(encoding) = encoding_rule_for(rules, root, path) {
        return encoding;
    }
    if opts
        .bom
        .unwrap_or_else(|| content.is_some_and(|text| text.starts_with('\u{feff}')))
    {
        FileEncoding::Utf8Bom
    } else {
        FileEncoding::Utf8
    }
}

fn effective_encoding(s: &IdeState, f: &FileEntry) -> FileEncoding {
    resolve_encoding(
        &s.preferences.editor_options.file_encodings,
        &s.project.root,
        &f.full_path,
        options(s, f),
        f.content.as_deref(),
    )
}

fn encode_legacy(
    body: &str,
    encoding: &'static encoding_rs::Encoding,
) -> Result<Vec<u8>, Unencodable> {
    let (bytes, _, had_unmappable) = encoding.encode(body);
    if !had_unmappable {
        return Ok(bytes.into_owned());
    }
    let mut bad = UnencodableBuilder::default();
    let mut buf = [0u8; 4];
    for ch in body.chars() {
        if encoding.encode(ch.encode_utf8(&mut buf)).2 {
            bad.push(ch);
        }
    }
    Err(bad.finish().unwrap_or(Unencodable {
        chars: Vec::new(),
        total: 0,
    }))
}
pub(crate) fn encoding() -> FileEncoding {
    state().with(|s| {
        file(s, s.groups.focused)
            .map(|f| effective_encoding(s, f))
            .unwrap_or(FileEncoding::Utf8)
    })
}
pub(crate) fn encoding_for(s: &IdeState, path: &std::path::Path) -> FileEncoding {
    let opts = s.formats.get(path).copied().unwrap_or_default();
    let content = s
        .files
        .iter()
        .find(|f| f.full_path == path)
        .and_then(|f| f.content.as_deref());
    resolve_encoding(
        &s.preferences.editor_options.file_encodings,
        &s.project.root,
        path,
        opts,
        content,
    )
}
/// Encoding used to decode bytes on disk. While a conversion is pending, disk
/// still holds the previous encoding until a save commits the new one.
pub(crate) fn disk_encoding_for(s: &IdeState, path: &std::path::Path) -> FileEncoding {
    let opts = s.formats.get(path);
    opts.and_then(|o| o.persisted_encoding)
        .or_else(|| opts.and_then(|o| o.disk_encoding))
        .unwrap_or_else(|| encoding_for(s, path))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EncodingReloadTarget {
    Encoding(FileEncoding),
    Auto,
}

impl EncodingReloadTarget {
    fn resolve(self, bytes: &[u8]) -> FileEncoding {
        match self {
            Self::Encoding(encoding) => encoding,
            Self::Auto => detect_encoding(bytes),
        }
    }

    pub(crate) fn label(self) -> SharedString {
        match self {
            Self::Encoding(encoding) => encoding.label().into(),
            Self::Auto => nsh_core::t!("navigation.detect_encoding").into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DecodeMismatch {
    pub(crate) encoding: FileEncoding,
    pub(crate) loss: DecodeLoss,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EncodingReloadPrompt {
    pub(crate) path: PathBuf,
    pub(crate) file: String,
    pub(crate) target: EncodingReloadTarget,
    pub(crate) error: Option<String>,
    /// Present while the selected encoding cannot decode the file without
    /// replacing invalid bytes.
    pub(crate) mismatch: Option<DecodeMismatch>,
}

#[derive(Clone, Default)]
struct EncodingReloadState(Option<EncodingReloadPrompt>);

fn reload_prompt() -> Signal<EncodingReloadState> {
    crate::projects::local::<EncodingReloadState>()
}

pub(crate) fn encoding_reload_open() -> bool {
    reload_prompt().with(|state| state.0.is_some())
}

pub(crate) fn encoding_reload_prompt() -> Option<EncodingReloadPrompt> {
    reload_prompt().with(|state| state.0.clone())
}

pub(crate) fn cancel_encoding_reload() {
    cancel_pending_reload_task();
    reload_prompt().set(EncodingReloadState(None));
}

#[derive(Clone, Default)]
struct ReloadTaskState {
    generation: u64,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

fn reload_task_state() -> Signal<ReloadTaskState> {
    crate::projects::local::<ReloadTaskState>()
}

fn cancel_pending_reload_task() {
    let previous = reload_task_state().with_untracked(|state| state.cancel.clone());
    if let Some(cancel) = previous {
        cancel.store(true, std::sync::atomic::Ordering::Release);
    }
    reload_task_state().update(|state| {
        state.generation = state.generation.wrapping_add(1);
        state.cancel = None;
    });
}

fn begin_reload_task() -> (u64, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let previous = reload_task_state().with_untracked(|state| state.cancel.clone());
    if let Some(previous) = previous {
        previous.store(true, std::sync::atomic::Ordering::Release);
    }
    let generation = reload_task_state().with_untracked(|state| state.generation.wrapping_add(1));
    reload_task_state().set(ReloadTaskState {
        generation,
        cancel: Some(cancel.clone()),
    });
    (generation, cancel)
}

fn reload_task_is_current(generation: u64) -> bool {
    reload_task_state().with_untracked(|state| state.generation == generation)
}

fn finish_reload_task(generation: u64) {
    reload_task_state().update(|state| {
        if state.generation == generation {
            state.cancel = None;
        }
    });
}

#[cfg(test)]
pub(crate) fn encoding_reload_pending() -> bool {
    reload_task_state().with(|state| state.cancel.is_some())
}

#[derive(Clone)]
struct DocumentGuard {
    group: GroupId,
    active: Option<usize>,
    index: usize,
    path: PathBuf,
    content: Option<SharedString>,
    dirty: bool,
}

fn document_guard(s: &IdeState) -> Option<DocumentGuard> {
    let index = s.pane_index(s.groups.focused)?;
    let file = s.files.get(index)?;
    Some(DocumentGuard {
        group: s.groups.focused,
        active: s.active_file_index,
        index,
        path: file.full_path.clone(),
        content: file.content.clone(),
        dirty: file.dirty,
    })
}

fn document_guard_current(s: &IdeState, guard: &DocumentGuard) -> bool {
    s.groups.focused == guard.group
        && s.active_file_index == guard.active
        && s.files.get(guard.index).is_some_and(|file| {
            file.full_path == guard.path
                && file.dirty == guard.dirty
                && file.content == guard.content
        })
}

#[derive(Debug)]
enum EncodingReloadError {
    Io(std::io::Error),
    NotOpen,
    Cancelled,
    Join(String),
}

impl EncodingReloadError {
    fn message(&self, file: &str) -> String {
        match self {
            Self::Io(error) => reload_io_failed(file, error),
            Self::NotOpen => {
                nsh_core::t!("editor.reload_encoding_missing", file = file).to_string()
            }
            Self::Cancelled => String::new(),
            Self::Join(detail) => nsh_core::t!(
                "editor.reload_encoding_failed",
                file = file,
                error = detail.clone()
            )
            .to_string(),
        }
    }
}

fn reload_io_failed(file: &str, error: &std::io::Error) -> String {
    let detail = error.to_string();
    let reason = match error.kind() {
        std::io::ErrorKind::NotFound => {
            nsh_core::t!("editor.reload_encoding_not_found").to_string()
        }
        std::io::ErrorKind::PermissionDenied => {
            nsh_core::t!("editor.reload_encoding_permission_denied").to_string()
        }
        std::io::ErrorKind::IsADirectory => {
            nsh_core::t!("editor.reload_encoding_not_file").to_string()
        }
        _ => detail.clone(),
    };
    let error = if reason == detail {
        detail
    } else {
        format!("{reason} ({detail})")
    };
    nsh_core::t!("editor.reload_encoding_failed", file = file, error = error).to_string()
}

fn fail_encoding_reload(error: String) {
    reload_prompt().update(|state| {
        if let Some(prompt) = state.0.as_mut() {
            prompt.error = Some(error.clone());
        }
    });
    state().update(|s| {
        s.status_message = super::StatusText::Custom(error.into());
    });
}

enum LoadedEncodingOutcome {
    Decoded { text: String, replaced: usize },
    Mismatch(DecodeMismatch),
}

struct LoadedEncoding {
    encoding: FileEncoding,
    outcome: LoadedEncodingOutcome,
}

fn decode_encoding_snapshot(
    bytes: &[u8],
    target: EncodingReloadTarget,
    allow_lossy: bool,
) -> LoadedEncoding {
    let encoding = target.resolve(bytes);
    let (text, loss) = decode_bytes_checked(bytes, encoding);
    let outcome = match loss {
        Some(loss) if !allow_lossy => {
            LoadedEncodingOutcome::Mismatch(DecodeMismatch { encoding, loss })
        }
        Some(loss) => LoadedEncodingOutcome::Decoded {
            text,
            replaced: loss.replacements,
        },
        None => LoadedEncodingOutcome::Decoded { text, replaced: 0 },
    };
    LoadedEncoding { encoding, outcome }
}

fn read_file_bytes(
    service: &dyn open_deveco_core::ProjectService,
    path: &std::path::Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<u8>, EncodingReloadError> {
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err(EncodingReloadError::Cancelled);
    }
    let bytes = service
        .read_project_file_bytes(path)
        .map_err(EncodingReloadError::Io)?;
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err(EncodingReloadError::Cancelled);
    }
    Ok(bytes)
}

fn read_encoding_snapshot(
    service: &dyn open_deveco_core::ProjectService,
    path: &std::path::Path,
    target: EncodingReloadTarget,
    allow_lossy: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<LoadedEncoding, EncodingReloadError> {
    let bytes = read_file_bytes(service, path, cancel)?;
    Ok(decode_encoding_snapshot(&bytes, target, allow_lossy))
}

async fn read_file_bytes_async(
    service: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    path: PathBuf,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<Vec<u8>, EncodingReloadError> {
    match blocking(move || read_file_bytes(service.as_ref(), &path, &cancel)).await {
        Ok(result) => result,
        Err(error) => Err(EncodingReloadError::Join(error.to_string())),
    }
}

async fn read_encoding_snapshot_async(
    service: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    path: PathBuf,
    target: EncodingReloadTarget,
    allow_lossy: bool,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<LoadedEncoding, EncodingReloadError> {
    match blocking(move || {
        read_encoding_snapshot(service.as_ref(), &path, target, allow_lossy, &cancel)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(EncodingReloadError::Join(error.to_string())),
    }
}

fn commit_encoding_reload(
    path: &std::path::Path,
    encoding: FileEncoding,
    text: String,
    replaced: usize,
) -> Result<(), EncodingReloadError> {
    let Some(index) =
        state().with_untracked(|s| s.files.iter().position(|entry| entry.full_path == path))
    else {
        return Err(EncodingReloadError::NotOpen);
    };
    let services = crate::services::app_services();
    let mut disk_ops = Vec::new();
    let mut bp_sync = None;
    state().update(|s| {
        let opts = s.formats.entry(path.to_path_buf()).or_default();
        opts.encoding = Some(encoding);
        opts.bom = Some(encoding == FileEncoding::Utf8Bom);
        opts.persisted_encoding = None;
        opts.disk_encoding = Some(encoding);
        opts.encoding_only_dirty = false;
        bp_sync =
            super::editor::apply_disk_reload(s, &services, index, text.clone(), &mut disk_ops);
        for (other, entry) in s.files.iter_mut().enumerate() {
            if other != index && entry.full_path == path {
                entry.content = Some(text.clone().into());
                entry.dirty = false;
            }
        }
        let mut message = format!(
            "{} → {}",
            nsh_core::t!("navigation.reload"),
            encoding.label()
        );
        if replaced > 0 {
            message.push_str(" · ");
            message.push_str(
                &nsh_core::t!("editor.reload_encoding_lossy_status", count = replaced).to_string(),
            );
        }
        s.status_message = super::StatusText::DebugNotice(message.into());
    });
    super::editor::apply_disk_sync_ops(disk_ops);
    super::debug::apply_breakpoint_edit_sync(bp_sync);
    Ok(())
}

struct CleanReloadRequest {
    generation: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    service: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    path: PathBuf,
    file: String,
    target: EncodingReloadTarget,
    guard: DocumentGuard,
}

enum PreparedReload {
    Prompt(EncodingReloadPrompt),
    Clean(CleanReloadRequest),
}

fn prepare_encoding_reload(target: EncodingReloadTarget) -> Option<PreparedReload> {
    if reload_prompt().with_untracked(|state| state.0.is_some()) {
        return None;
    }
    let (path, file, dirty, guard) = state().with_untracked(|s| {
        let focused = file(s, s.groups.focused)?;
        let path = focused.full_path.clone();
        let dirty = focused.dirty
            || s.files
                .iter()
                .any(|entry| entry.full_path == path && entry.dirty);
        Some((path, focused.path.to_string(), dirty, document_guard(s)?))
    })?;
    if dirty {
        cancel_pending_reload_task();
        return Some(PreparedReload::Prompt(EncodingReloadPrompt {
            path,
            file,
            target,
            error: None,
            mismatch: None,
        }));
    }
    let (generation, cancel) = begin_reload_task();
    Some(PreparedReload::Clean(CleanReloadRequest {
        generation,
        cancel,
        service: crate::services::app_services().project,
        path,
        file,
        target,
        guard,
    }))
}

fn complete_clean_reload(
    request: CleanReloadRequest,
    result: Result<LoadedEncoding, EncodingReloadError>,
) {
    if !reload_task_is_current(request.generation) {
        return;
    }
    let current = state().with_untracked(|s| {
        document_guard_current(s, &request.guard)
            && !s
                .files
                .iter()
                .any(|entry| entry.full_path == request.path && entry.dirty)
    });
    if !current {
        finish_reload_task(request.generation);
        return;
    }
    finish_reload_task(request.generation);
    match result {
        Err(EncodingReloadError::Cancelled) => {}
        Err(error) => fail_encoding_reload(error.message(&request.file)),
        Ok(loaded) => match loaded.outcome {
            LoadedEncodingOutcome::Decoded { text, replaced } => {
                if let Err(error) =
                    commit_encoding_reload(&request.path, loaded.encoding, text, replaced)
                {
                    fail_encoding_reload(error.message(&request.file));
                }
            }
            LoadedEncodingOutcome::Mismatch(mismatch) => {
                reload_prompt().set(EncodingReloadState(Some(EncodingReloadPrompt {
                    path: request.path,
                    file: request.file,
                    target: request.target,
                    error: None,
                    mismatch: Some(mismatch),
                })));
            }
        },
    }
}

fn spawn_clean_reload(request: CleanReloadRequest) {
    let service = request.service.clone();
    let path = request.path.clone();
    let target = request.target;
    let cancel = request.cancel.clone();
    spawn(async move {
        let result = read_encoding_snapshot_async(service, path, target, false, cancel).await;
        complete_clean_reload(request, result);
    });
}

fn request_encoding_reload(target: EncodingReloadTarget) {
    match prepare_encoding_reload(target) {
        Some(PreparedReload::Prompt(prompt)) => {
            reload_prompt().set(EncodingReloadState(Some(prompt)));
        }
        Some(PreparedReload::Clean(request)) => spawn_clean_reload(request),
        None => {}
    }
}

pub(crate) fn reload_auto_encoding() {
    request_encoding_reload(EncodingReloadTarget::Auto);
}

pub(crate) fn reload_with_encoding(target: FileEncoding) {
    request_encoding_reload(EncodingReloadTarget::Encoding(target));
}

#[cfg(test)]
fn request_encoding_reload_blocking(target: EncodingReloadTarget) {
    match prepare_encoding_reload(target) {
        Some(PreparedReload::Prompt(prompt)) => {
            reload_prompt().set(EncodingReloadState(Some(prompt)));
        }
        Some(PreparedReload::Clean(request)) => {
            let result = read_encoding_snapshot(
                request.service.as_ref(),
                &request.path,
                request.target,
                false,
                &request.cancel,
            );
            complete_clean_reload(request, result);
        }
        None => {}
    }
}

#[cfg(test)]
pub(crate) fn reload_auto_encoding_blocking() {
    request_encoding_reload_blocking(EncodingReloadTarget::Auto);
}

#[cfg(test)]
pub(crate) fn reload_with_encoding_blocking(target: FileEncoding) {
    request_encoding_reload_blocking(EncodingReloadTarget::Encoding(target));
}

/// Retry a mismatched reload with another explicit encoding.
pub(crate) fn retry_encoding_reload(target: FileEncoding) {
    retry_reload_target(EncodingReloadTarget::Encoding(target));
}

/// Retry a mismatched reload with automatic encoding detection.
pub(crate) fn retry_auto_encoding_reload() {
    retry_reload_target(EncodingReloadTarget::Auto);
}

struct PromptLoadRequest {
    generation: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    service: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    path: PathBuf,
    file: String,
    target: EncodingReloadTarget,
    allow_lossy: bool,
    guard: Option<DocumentGuard>,
}

#[derive(Clone, Copy)]
enum PromptLoadKind {
    Retry,
    Accept,
}

fn prepare_prompt_load(
    target: Option<EncodingReloadTarget>,
    allow_lossy: bool,
) -> Option<PromptLoadRequest> {
    let prompt = reload_prompt().with_untracked(|state| state.0.clone())?;
    prompt.mismatch?;
    let guard = state().with_untracked(document_guard);
    let (generation, cancel) = begin_reload_task();
    Some(PromptLoadRequest {
        generation,
        cancel,
        service: crate::services::app_services().project,
        path: prompt.path,
        file: prompt.file,
        target: target.unwrap_or(prompt.target),
        allow_lossy,
        guard,
    })
}

fn prompt_still_open(path: &std::path::Path) -> bool {
    reload_prompt()
        .with_untracked(|state| state.0.as_ref().is_some_and(|prompt| prompt.path == path))
}

fn prompt_load_current(request: &PromptLoadRequest) -> bool {
    prompt_still_open(&request.path)
        && match &request.guard {
            Some(guard) => state().with_untracked(|s| document_guard_current(s, guard)),
            None => true,
        }
}

fn complete_prompt_load(
    request: PromptLoadRequest,
    kind: PromptLoadKind,
    result: Result<LoadedEncoding, EncodingReloadError>,
) {
    if !reload_task_is_current(request.generation) {
        return;
    }
    if !prompt_load_current(&request) {
        finish_reload_task(request.generation);
        return;
    }
    finish_reload_task(request.generation);
    match result {
        Err(EncodingReloadError::Cancelled) => {}
        Err(error) => match kind {
            PromptLoadKind::Retry => {
                reload_prompt().update(|state| {
                    if let Some(prompt) = state.0.as_mut() {
                        prompt.target = request.target;
                        prompt.error = Some(error.message(&request.file));
                    }
                });
            }
            PromptLoadKind::Accept => fail_encoding_reload(error.message(&request.file)),
        },
        Ok(loaded) => match loaded.outcome {
            LoadedEncodingOutcome::Decoded { text, replaced } => {
                match commit_encoding_reload(&request.path, loaded.encoding, text, replaced) {
                    Ok(()) => cancel_encoding_reload(),
                    Err(error) => match kind {
                        PromptLoadKind::Retry => {
                            reload_prompt().update(|state| {
                                if let Some(prompt) = state.0.as_mut() {
                                    prompt.target = request.target;
                                    prompt.error = Some(error.message(&request.file));
                                }
                            });
                        }
                        PromptLoadKind::Accept => {
                            fail_encoding_reload(error.message(&request.file));
                        }
                    },
                }
            }
            LoadedEncodingOutcome::Mismatch(mismatch) => {
                if matches!(kind, PromptLoadKind::Retry) {
                    reload_prompt().update(|state| {
                        if let Some(prompt) = state.0.as_mut() {
                            prompt.target = request.target;
                            prompt.mismatch = Some(mismatch);
                            prompt.error = None;
                        }
                    });
                }
            }
        },
    }
}

fn spawn_prompt_load(request: PromptLoadRequest, kind: PromptLoadKind) {
    let service = request.service.clone();
    let path = request.path.clone();
    let target = request.target;
    let allow_lossy = request.allow_lossy;
    let cancel = request.cancel.clone();
    spawn(async move {
        let result = read_encoding_snapshot_async(service, path, target, allow_lossy, cancel).await;
        complete_prompt_load(request, kind, result);
    });
}

fn retry_reload_target(target: EncodingReloadTarget) {
    if let Some(request) = prepare_prompt_load(Some(target), false) {
        spawn_prompt_load(request, PromptLoadKind::Retry);
    }
}

/// Explicitly reload accepting any replacement characters introduced by the
/// selected encoding. The disk file is never modified by a reload.
pub(crate) fn accept_lossy_encoding_reload() {
    if let Some(request) = prepare_prompt_load(None, true) {
        spawn_prompt_load(request, PromptLoadKind::Accept);
    }
}

#[cfg(test)]
fn retry_reload_target_blocking(target: EncodingReloadTarget) {
    if let Some(request) = prepare_prompt_load(Some(target), false) {
        let result = read_encoding_snapshot(
            request.service.as_ref(),
            &request.path,
            request.target,
            request.allow_lossy,
            &request.cancel,
        );
        complete_prompt_load(request, PromptLoadKind::Retry, result);
    }
}

#[cfg(test)]
pub(crate) fn retry_encoding_reload_blocking(target: FileEncoding) {
    retry_reload_target_blocking(EncodingReloadTarget::Encoding(target));
}

#[cfg(test)]
pub(crate) fn accept_lossy_encoding_reload_blocking() {
    if let Some(request) = prepare_prompt_load(None, true) {
        let result = read_encoding_snapshot(
            request.service.as_ref(),
            &request.path,
            request.target,
            request.allow_lossy,
            &request.cancel,
        );
        complete_prompt_load(request, PromptLoadKind::Accept, result);
    }
}

struct ResolveReloadRequest {
    generation: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    service: std::sync::Arc<dyn open_deveco_core::ProjectService>,
    prompt: EncodingReloadPrompt,
    save: bool,
    index: usize,
    guard: Option<DocumentGuard>,
}

fn prepare_resolve_reload(save: bool) -> Option<ResolveReloadRequest> {
    let prompt = reload_prompt().with_untracked(|state| state.0.clone())?;
    let Some(index) = state().with_untracked(|s| {
        s.files
            .iter()
            .position(|entry| entry.full_path == prompt.path)
    }) else {
        fail_encoding_reload(EncodingReloadError::NotOpen.message(&prompt.file));
        return None;
    };
    let guard = state().with_untracked(document_guard);
    let (generation, cancel) = begin_reload_task();
    Some(ResolveReloadRequest {
        generation,
        cancel,
        service: crate::services::app_services().project,
        prompt,
        save,
        index,
        guard,
    })
}

fn resolve_request_current(request: &ResolveReloadRequest) -> bool {
    reload_task_is_current(request.generation)
        && prompt_still_open(&request.prompt.path)
        && match &request.guard {
            Some(guard) => state().with_untracked(|s| document_guard_current(s, guard)),
            None => true,
        }
}

/// Handle the readability preflight of Save & Reload. Returns true when the
/// reload should continue with reading the post-save snapshot.
fn resolve_preflight(
    request: &mut ResolveReloadRequest,
    result: Result<Vec<u8>, EncodingReloadError>,
) -> bool {
    if !resolve_request_current(request) {
        finish_reload_task(request.generation);
        return false;
    }
    match result {
        Err(EncodingReloadError::Cancelled) => {
            finish_reload_task(request.generation);
            false
        }
        Err(error) => {
            finish_reload_task(request.generation);
            fail_encoding_reload(error.message(&request.prompt.file));
            false
        }
        Ok(_) => {
            if !super::editor::save_for_encoding_reload(request.index) {
                if super::editor::disk_conflict_open() {
                    cancel_encoding_reload();
                } else {
                    finish_reload_task(request.generation);
                    let save_failed = nsh_core::t!(
                        "editor.reload_encoding_save_failed",
                        file = request.prompt.file
                    )
                    .to_string();
                    let message = super::status_message().to_string();
                    fail_encoding_reload(if message.is_empty() {
                        save_failed
                    } else {
                        format!("{save_failed} ({message})")
                    });
                }
                return false;
            }
            request.guard = state().with_untracked(document_guard);
            true
        }
    }
}

fn complete_resolve_reload(
    request: ResolveReloadRequest,
    result: Result<LoadedEncoding, EncodingReloadError>,
) {
    if !resolve_request_current(&request) {
        finish_reload_task(request.generation);
        return;
    }
    finish_reload_task(request.generation);
    match result {
        Err(EncodingReloadError::Cancelled) => {}
        Err(error) => fail_encoding_reload(error.message(&request.prompt.file)),
        Ok(loaded) => match loaded.outcome {
            LoadedEncodingOutcome::Decoded { text, replaced } => {
                match commit_encoding_reload(&request.prompt.path, loaded.encoding, text, replaced)
                {
                    Ok(()) => cancel_encoding_reload(),
                    Err(error) => fail_encoding_reload(error.message(&request.prompt.file)),
                }
            }
            LoadedEncodingOutcome::Mismatch(mismatch) => {
                reload_prompt().update(|state| {
                    if let Some(prompt) = state.0.as_mut() {
                        prompt.mismatch = Some(mismatch);
                        prompt.error = None;
                    }
                });
            }
        },
    }
}

async fn run_resolve_reload(mut request: ResolveReloadRequest) {
    if request.save {
        let result = read_file_bytes_async(
            request.service.clone(),
            request.prompt.path.clone(),
            request.cancel.clone(),
        )
        .await;
        if !resolve_preflight(&mut request, result) {
            return;
        }
    }
    let target = request.prompt.target;
    let result = read_encoding_snapshot_async(
        request.service.clone(),
        request.prompt.path.clone(),
        target,
        false,
        request.cancel.clone(),
    )
    .await;
    complete_resolve_reload(request, result);
}

/// Resolve the confirmation for a dirty buffer. `save` persists the current
/// buffer with its current encoding before reading the file back with the
/// requested encoding; otherwise the buffer is replaced by the disk contents.
pub(crate) fn resolve_encoding_reload(save: bool) {
    if let Some(request) = prepare_resolve_reload(save) {
        spawn(async move { run_resolve_reload(request).await });
    }
}

#[cfg(test)]
pub(crate) fn resolve_encoding_reload_blocking(save: bool) {
    let Some(mut request) = prepare_resolve_reload(save) else {
        return;
    };
    if save {
        let result = read_file_bytes(
            request.service.as_ref(),
            &request.prompt.path,
            &request.cancel,
        );
        if !resolve_preflight(&mut request, result) {
            return;
        }
    }
    let target = request.prompt.target;
    let result = read_encoding_snapshot(
        request.service.as_ref(),
        &request.prompt.path,
        target,
        false,
        &request.cancel,
    );
    complete_resolve_reload(request, result);
}

pub(crate) fn convert_to_encoding(target: FileEncoding) {
    if locked(focused_group()) {
        return;
    }
    let Some((path, before, persisted, was_pending, was_dirty, encoding_only_dirty)) = state()
        .with_untracked(|s| {
            let file = file(s, s.groups.focused)?;
            let options = options(s, file);
            let before = effective_encoding(s, file);
            let persisted = options
                .persisted_encoding
                .or(options.disk_encoding)
                .unwrap_or(before);
            Some((
                file.full_path.clone(),
                before,
                persisted,
                options.persisted_encoding.is_some(),
                file.dirty,
                options.encoding_only_dirty,
            ))
        })
    else {
        return;
    };
    if before == target {
        return;
    }
    let pending = target != persisted;
    edit(|o| {
        o.encoding = Some(target);
        o.bom = Some(target == FileEncoding::Utf8Bom);
        o.disk_encoding = Some(persisted);
        o.persisted_encoding = pending.then_some(persisted);
        if pending {
            if !was_pending {
                o.encoding_only_dirty = !was_dirty;
            }
        } else {
            o.encoding_only_dirty = false;
        }
    });
    let content_before = super::active_content();
    super::update_active_content(content_before.clone());
    let content_changed = super::active_content() != content_before;
    let encoding_only = !pending && encoding_only_dirty && !content_changed;
    let matches_baseline = !pending
        && (encoding_only
            || super::editor::disk_baseline(&path).is_some_and(|baseline| {
                state().with_untracked(|s| {
                    s.files
                        .iter()
                        .find(|f| f.full_path == path)
                        .and_then(|f| f.content.as_deref())
                        == Some(baseline.as_str())
                })
            }));
    state().update(|s| {
        if pending {
            if let Some(file) = s.files.iter_mut().find(|f| f.full_path == path) {
                file.dirty = true;
            }
        } else if matches_baseline
            && let Some(file) = s.files.iter_mut().find(|f| f.full_path == path)
        {
            file.dirty = false;
        }
        let message = if pending {
            format!(
                "{} → {} · {}",
                nsh_core::t!("navigation.convert"),
                target.label(),
                nsh_core::t!("status.encoding_pending")
            )
        } else {
            format!(
                "{} → {}",
                nsh_core::t!("navigation.convert"),
                target.label()
            )
        };
        s.status_message = super::StatusText::DebugNotice(message.into());
    });
}
pub(crate) fn set_ending(value: Ending) {
    if locked(focused_group()) || ending() == value {
        return;
    }
    edit(|o| o.ending = Some(value));
    super::update_active_content(super::active_content());
}
pub(crate) fn reset_ending() {
    if locked(focused_group()) || !ending_overridden() {
        return;
    }
    edit(|o| o.ending = None);
    super::update_active_content(super::active_content());
}
pub(crate) fn toggle_bom() {
    let Some(target) = bom_toggle_target(encoding()) else {
        return;
    };
    convert_to_encoding(target);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndentSource {
    FileOverride,
    Language,
    GlobalSettings,
    EditorConfig,
    Detected,
    Default,
}

impl IndentSource {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::FileOverride => "navigation.indent_source_file",
            Self::Language => "navigation.indent_source_language",
            Self::GlobalSettings => "navigation.indent_source_global",
            Self::EditorConfig => "navigation.indent_source_editorconfig",
            Self::Detected => "navigation.indent_source_detected",
            Self::Default => "navigation.indent_source_default",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IndentResolution {
    pub(crate) width: u32,
    pub(crate) spaces: bool,
    pub(crate) source: IndentSource,
}

fn editorconfig_has_indent(options: &open_deveco_core::EditorConfigOptions) -> bool {
    options.indent_style.is_some() || options.indent_size.is_some() || options.tab_width.is_some()
}

fn global_indent_is_default(preferences: &open_deveco_core::IdePreferences) -> bool {
    preferences.tab_width == open_deveco_core::model::DEFAULT_TAB_WIDTH
        && preferences.spaces == open_deveco_core::model::DEFAULT_INDENT_SPACES
}

/// Resolve indentation from a file override, EditorConfig, explicit language
/// or global settings, content detection (when enabled), or the default.
pub(crate) fn resolve_indent(
    preferences: &open_deveco_core::IdePreferences,
    language: open_deveco_core::LanguageId,
    content: Option<&str>,
    manual: Option<(u32, bool)>,
    editorconfig: open_deveco_core::EditorConfigOptions,
) -> IndentResolution {
    if let Some((width, spaces)) = manual {
        return IndentResolution {
            width,
            spaces,
            source: IndentSource::FileOverride,
        };
    }
    let language_style = preferences.editor_options.code_style.get(language);
    let (base_width, base_spaces) = language_style
        .map(|style| (u32::from(style.indent_width), style.spaces))
        .unwrap_or((u32::from(preferences.tab_width), preferences.spaces));
    if editorconfig_has_indent(&editorconfig) {
        let (width, spaces) = editorconfig.indentation(base_width, base_spaces);
        return IndentResolution {
            width,
            spaces,
            source: IndentSource::EditorConfig,
        };
    }
    if language_style.is_some() {
        return IndentResolution {
            width: base_width,
            spaces: base_spaces,
            source: IndentSource::Language,
        };
    }
    if !global_indent_is_default(preferences) {
        return IndentResolution {
            width: base_width,
            spaces: base_spaces,
            source: IndentSource::GlobalSettings,
        };
    }
    if preferences.editor_options.detect_indent
        && let Some((width, spaces)) =
            content.and_then(|text| open_deveco_core::detect_indent(text, base_width))
    {
        return IndentResolution {
            width,
            spaces,
            source: IndentSource::Detected,
        };
    }
    IndentResolution {
        width: base_width,
        spaces: base_spaces,
        source: IndentSource::Default,
    }
}

fn resolve_file(
    preferences: &open_deveco_core::IdePreferences,
    s: &IdeState,
    f: &FileEntry,
) -> IndentResolution {
    resolve_indent(
        preferences,
        f.language,
        f.content.as_deref(),
        options(s, f).indent,
        editorconfig_for(s, f),
    )
}

pub(crate) fn indent_resolution(split: impl Into<GroupId>) -> IndentResolution {
    let group = split.into();
    state().with(|s| {
        if let Some(f) = file(s, group) {
            return resolve_file(&s.preferences, s, f);
        }
        IndentResolution {
            width: s.preferences.tab_width.into(),
            spaces: s.preferences.spaces,
            source: if global_indent_is_default(&s.preferences) {
                IndentSource::Default
            } else {
                IndentSource::GlobalSettings
            },
        }
    })
}

pub(crate) fn indent(split: impl Into<GroupId>) -> (u32, bool) {
    let resolution = indent_resolution(split);
    (resolution.width, resolution.spaces)
}

#[cfg(test)]
fn resolved_indent(
    style: Option<open_deveco_core::model::LanguageStyle>,
    default_width: u32,
    default_spaces: bool,
    editorconfig: &open_deveco_core::EditorConfigOptions,
) -> (u32, bool) {
    let (width, spaces) = style
        .map(|style| (u32::from(style.indent_width), style.spaces))
        .unwrap_or((default_width, default_spaces));
    editorconfig.indentation(width, spaces)
}

fn resolved_tab_width(
    style: Option<open_deveco_core::model::LanguageStyle>,
    default_width: u32,
    editorconfig: &open_deveco_core::EditorConfigOptions,
) -> u32 {
    let width = style
        .map(|style| u32::from(style.tab_width))
        .unwrap_or(default_width);
    editorconfig.tab_width(width)
}

/// Columns a tab character occupies when rendering the active document.
pub(crate) fn tab_width(split: impl Into<GroupId>) -> u32 {
    let group = split.into();
    state().with(|s| {
        let default = s.preferences.tab_width.into();
        let Some(f) = file(s, group) else {
            return default;
        };
        resolved_tab_width(
            s.preferences.editor_options.code_style.get(f.language),
            default,
            &editorconfig_for(s, f),
        )
    })
}

fn style_language_for_syntax(syntax: &str) -> Option<LanguageId> {
    match syntax {
        "arkts" => Some(LanguageId::ArkTs),
        "typescript" | "tsx" | "javascript" | "jsx" => Some(LanguageId::TypeScript),
        "json5" | "json" => Some(LanguageId::Json5),
        "cpp" | "c" | "c++" => Some(LanguageId::Cpp),
        "hml" | "xml" | "html" => Some(LanguageId::Hml),
        "css" => Some(LanguageId::Css),
        _ => None,
    }
}

fn style_language_for_language(language: LanguageId) -> Option<LanguageId> {
    match language {
        LanguageId::ArkTs
        | LanguageId::TypeScript
        | LanguageId::Json5
        | LanguageId::Cpp
        | LanguageId::Hml
        | LanguageId::Css => Some(language),
        _ => None,
    }
}

fn style_language(s: &IdeState, f: &FileEntry) -> Option<LanguageId> {
    let (syntax, _) = super::editor::resolve_editor_mode(s, f);
    style_language_for_syntax(syntax.as_str()).or_else(|| style_language_for_language(f.language))
}

/// Code style page for the language displayed in the focused editor, if that
/// language has configurable code style settings.
pub(crate) fn active_style_language() -> Option<LanguageId> {
    state().with(|s| {
        let f = file(s, s.groups.focused)?;
        style_language(s, f)
    })
}

/// Open the language's code style page without touching this file's override.
pub(crate) fn open_code_style_settings() {
    let Some(language) = active_style_language() else {
        return;
    };
    super::select_settings_page(super::SettingsPage::CodeStyle);
    super::set_code_style_language(language);
}

pub(crate) fn detect_indent_enabled() -> bool {
    state().with(|s| s.preferences.editor_options.detect_indent)
}

pub(crate) fn set_detect_indent(enabled: bool) {
    if detect_indent_enabled() == enabled {
        return;
    }
    if let Err(error) = super::settings::try_quick_preference(|preferences| {
        preferences.editor_options.detect_indent = enabled;
    }) {
        super::welcome_error(error.to_string());
    }
}

pub(crate) fn toggle_detect_indent() {
    set_detect_indent(!detect_indent_enabled());
}

pub(super) fn set_encoding(s: &mut IdeState, path: &std::path::Path, encoding: FileEncoding) {
    let opts = s.formats.entry(path.to_owned()).or_default();
    opts.encoding = Some(encoding);
    opts.bom = Some(encoding == FileEncoding::Utf8Bom);
}

pub(super) fn discard_encoding(formats: &mut Formats, path: &std::path::Path) {
    if let Some(options) = formats.get_mut(path) {
        options.bom = None;
        options.encoding = None;
        options.persisted_encoding = None;
        options.disk_encoding = None;
        options.encoding_only_dirty = false;
        options.ending = None;
    }
}

pub(super) fn mark_saved(formats: &mut Formats, path: &std::path::Path) {
    if let Some(options) = formats.get_mut(path) {
        options.persisted_encoding = None;
        options.encoding_only_dirty = false;
    }
}

/// Record the encoding whose bytes were just written to or read from disk.
pub(super) fn record_disk_encoding(
    formats: &mut Formats,
    path: &std::path::Path,
    encoding: FileEncoding,
) {
    formats.entry(path.to_owned()).or_default().disk_encoding = Some(encoding);
}

/// Restore the document encoding of a file recovered from Local History.
pub(super) fn restore_disk_encoding(
    s: &mut IdeState,
    path: &std::path::Path,
    encoding: FileEncoding,
) {
    let effective = encoding_for(s, path);
    let options = s.formats.entry(path.to_owned()).or_default();
    options.persisted_encoding = None;
    options.disk_encoding = Some(encoding);
    options.encoding_only_dirty = false;
    if effective != encoding {
        options.encoding = Some(encoding);
        options.bom = Some(encoding == FileEncoding::Utf8Bom);
    }
}

/// Seed the current disk encoding for documents restored with the project.
pub(super) fn seed_disk_encodings(s: &mut IdeState) {
    let rules = s.preferences.editor_options.file_encodings.clone();
    let root = s.project.root.clone();
    let formats = &mut s.formats;
    for file in &s.files {
        if file.content.is_none() {
            continue;
        }
        let opts = formats.get(&file.full_path).copied().unwrap_or_default();
        if opts.disk_encoding.is_some() {
            continue;
        }
        let encoding = resolve_encoding(
            &rules,
            &root,
            &file.full_path,
            opts,
            file.content.as_deref(),
        );
        formats
            .entry(file.full_path.clone())
            .or_default()
            .disk_encoding = Some(encoding);
    }
}

pub(super) fn clear_encoding_only_dirty(formats: &mut Formats, path: &std::path::Path) {
    if let Some(options) = formats.get_mut(path) {
        options.encoding_only_dirty = false;
    }
}

pub(super) fn has_pending_encoding(formats: &Formats, path: &std::path::Path) -> bool {
    formats
        .get(path)
        .is_some_and(|options| options.persisted_encoding.is_some())
}

/// Restore the disk encoding if a pending conversion is abandoned by a reload.
pub(super) fn discard_pending_encoding(formats: &mut Formats, path: &std::path::Path) {
    if let Some(options) = formats.get_mut(path)
        && let Some(persisted) = options.persisted_encoding.take()
    {
        options.encoding = Some(persisted);
        options.bom = Some(persisted == FileEncoding::Utf8Bom);
        options.disk_encoding = Some(persisted);
        options.encoding_only_dirty = false;
    }
}

pub(crate) fn set_indent(value: Option<(u32, bool)>) {
    if !locked(focused_group()) {
        edit(|o| o.indent = value)
    }
}

pub(super) fn read_only(s: &IdeState, file: &FileEntry) -> bool {
    super::tree_view::readonly(s, &file.full_path) || options(s, file).locked
}

pub(crate) fn tab_read_only(index: usize) -> bool {
    state().with(|s| s.files.get(index).is_none_or(|file| read_only(s, file)))
}

pub(crate) fn user_locked(s: &IdeState, path: &std::path::Path) -> bool {
    s.formats.get(path).is_some_and(|options| options.locked)
}

pub(crate) fn set_locked(s: &mut IdeState, path: &std::path::Path, locked: bool) {
    s.formats.entry(path.to_owned()).or_default().locked = locked;
}

pub(crate) fn locked(split: impl Into<GroupId>) -> bool {
    let group = split.into();
    state().with(|s| file(s, group).is_some_and(|f| !is_text(&f.full_path) || read_only(s, f)))
}
pub(crate) fn immutable() -> bool {
    state().with(|s| {
        file(s, s.groups.focused).is_some_and(|file| {
            !is_text(&file.full_path) || super::tree_view::readonly(s, &file.full_path)
        })
    })
}
pub(crate) fn toggle_lock() {
    edit(|o| o.locked = !o.locked);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[component]
    fn PreviewControls() -> impl IntoElement {
        use crate::store;
        use open_deveco_core::LanguageId;
        store::seed_plugin_editor();
        assert!(store::active_file_path().as_deref().is_some_and(is_text));
        for name in ["image.png", "entry.hap"] {
            state().update(|s| {
                let f = &mut s.files[0];
                f.full_path = name.into();
                f.content = Some(SharedString::default());
                f.language = LanguageId::PlainText;
            });
            assert!(!store::active_file_path().as_deref().is_some_and(is_text));
            toggle_bom();
            set_ending(Ending::Crlf);
            toggle_lock();
            store::set_language(Some(LanguageId::ArkTs));
            assert!(locked(focused_group()));
            state().with_untracked(|s| {
                let f = &s.files[0];
                assert_eq!(f.language, LanguageId::PlainText);
                assert!(!f.dirty);
                assert_eq!(f.content.as_deref(), Some(""));
                assert!(s.formats.is_empty());
            });
        }
        // SVG is editable source text so the media editor can show live vector previews.
        state().update(|s| {
            let f = &mut s.files[0];
            f.full_path = "icon.svg".into();
            f.content = Some(SharedString::default());
            f.language = LanguageId::PlainText;
        });
        assert!(store::active_file_path().as_deref().is_some_and(is_text));
        assert!(!locked(focused_group()));
        text("Read-only preview")
    }

    #[test]
    fn preview_tabs_never_apply_text_options_to_placeholders() -> Result<(), String> {
        let config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PreviewControls>());
        nsh_testing::Headless::start(config)
            .unwrap()
            .wait_for("Read-only preview")
    }

    #[test]
    fn normalize_only_the_editor_view() {
        assert_eq!(display("\u{feff}a\r\nb\r\n".into()).as_str(), "a\nb\n");
        assert_eq!(Ending::detect("a\r\nb"), Ending::Crlf);
        assert_eq!(Ending::detect("a\rb"), Ending::Cr);
    }

    #[test]
    fn indent_width_and_tab_width_resolve_independently() {
        let style = open_deveco_core::model::LanguageStyle {
            tab_width: 4,
            indent_width: 2,
            ..Default::default()
        };
        let plain = open_deveco_core::EditorConfigOptions::default();
        assert_eq!(resolved_indent(Some(style), 2, true, &plain), (2, true));
        assert_eq!(resolved_tab_width(Some(style), 2, &plain), 4);

        let editorconfig = open_deveco_core::EditorConfigOptions {
            indent_style: Some(open_deveco_core::IndentStyle::Tab),
            indent_size: Some(3),
            tab_width: Some(8),
            ..Default::default()
        };
        assert_eq!(
            resolved_indent(Some(style), 2, true, &editorconfig),
            (3, false)
        );
        assert_eq!(resolved_tab_width(Some(style), 2, &editorconfig), 8);

        assert_eq!(resolved_indent(None, 2, true, &plain), (2, true));
        assert_eq!(resolved_tab_width(None, 2, &plain), 2);
    }

    #[test]
    fn disk_encoding_tracks_persisted_encoding_while_conversion_is_pending() {
        let path = std::path::PathBuf::from("/tmp/encoding-pending.txt");
        let mut state = IdeState::default();
        state.files.push(FileEntry {
            full_path: path.clone(),
            path: "encoding-pending.txt".into(),
            display_name: "encoding-pending.txt".into(),
            language: LanguageId::PlainText,
            content: Some("text".into()),
            dirty: false,
            pinned: false,
        });
        state.formats.insert(
            path.clone(),
            Options {
                encoding: Some(FileEncoding::Utf16Le),
                bom: Some(false),
                persisted_encoding: Some(FileEncoding::Utf8),
                ..Default::default()
            },
        );
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf16Le);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Utf8);

        mark_saved(&mut state.formats, &path);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Utf16Le);

        state.formats.get_mut(&path).unwrap().encoding = Some(FileEncoding::Utf16Le);
        state.formats.get_mut(&path).unwrap().persisted_encoding = Some(FileEncoding::Utf8);
        discard_pending_encoding(&mut state.formats, &path);
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf8);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Utf8);
    }

    #[test]
    fn bom_capabilities_match_encoding_and_written_bytes() {
        use FileEncoding::*;
        let states = [
            (Utf8, BomState::Optional { present: false }),
            (Utf8Bom, BomState::Optional { present: true }),
            (Utf16Le, BomState::Intrinsic),
            (Utf16Be, BomState::Intrinsic),
            (Gbk, BomState::Unsupported),
            (Gb18030, BomState::Unsupported),
            (Iso88591, BomState::Unsupported),
        ];
        for (encoding, state) in states {
            assert_eq!(bom_state_for(encoding), state, "{encoding:?}");
        }
        assert_eq!(bom_toggle_target(Utf8), Some(Utf8Bom));
        assert_eq!(bom_toggle_target(Utf8Bom), Some(Utf8));
        for encoding in [Gbk, Gb18030, Utf16Le, Utf16Be, Iso88591] {
            assert_eq!(bom_toggle_target(encoding), None, "{encoding:?}");
        }

        let sample = "ab";
        assert_eq!(encode_bytes(sample, Utf8).unwrap(), b"ab");
        assert_eq!(encode_bytes(sample, Utf8Bom).unwrap(), b"\xEF\xBB\xBFab");
        assert_eq!(encode_bytes(sample, Utf16Le).unwrap(), b"\xFF\xFEa\0b\0");
        assert_eq!(encode_bytes(sample, Utf16Be).unwrap(), b"\xFE\xFF\0a\0b");
        assert_eq!(encode_bytes(sample, Gbk).unwrap(), b"ab");
        assert_eq!(encode_bytes(sample, Iso88591).unwrap(), b"ab");
    }

    #[test]
    fn encode_uses_rule_and_manual_override_utf8_bom_semantics() {
        use open_deveco_core::model::FileEncodingRule;
        let root = std::path::Path::new("/workspace");
        let path = root.join("src/active.ets");
        let mut state = IdeState::default();
        state.project.root = root.to_path_buf();
        state.preferences.editor_options.file_encodings = vec![FileEncodingRule {
            pattern: "*.ets".into(),
            encoding: FileEncoding::Utf8Bom,
        }];
        let file = FileEntry {
            full_path: path.clone(),
            path: "src/active.ets".into(),
            display_name: "active.ets".into(),
            language: LanguageId::ArkTs,
            content: Some("body\n".into()),
            dirty: false,
            pinned: false,
        };
        assert_eq!(effective_encoding(&state, &file), FileEncoding::Utf8Bom);
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf8Bom);
        assert_eq!(
            encode(&state, &file, "next\n".into()).as_str(),
            "\u{feff}next\n"
        );

        // An explicit per-file override wins over the matching rule.
        state.formats.insert(
            path.clone(),
            Options {
                encoding: Some(FileEncoding::Utf8),
                bom: Some(false),
                ..Default::default()
            },
        );
        assert_eq!(encode(&state, &file, "next\n".into()).as_str(), "next\n");
        state.formats.get_mut(&path).unwrap().encoding = Some(FileEncoding::Utf8Bom);
        state.formats.get_mut(&path).unwrap().bom = Some(true);
        assert_eq!(
            encode(&state, &file, "next\n".into()).as_str(),
            "\u{feff}next\n"
        );

        // Without formats, BOM auto-detection still follows content.
        state.formats.clear();
        state.preferences.editor_options.file_encodings.clear();
        let mut bom_file = file;
        bom_file.content = Some("\u{feff}body\n".into());
        assert_eq!(effective_encoding(&state, &bom_file), FileEncoding::Utf8Bom);
        assert_eq!(
            encode(&state, &bom_file, "next\n".into()).as_str(),
            "\u{feff}next\n"
        );
    }

    #[test]
    fn gbk_rejects_unrepresentable_characters_and_gb18030_round_trips_them() {
        let chinese = "中文注释，你好！";
        for enc in [FileEncoding::Gbk, FileEncoding::Gb18030] {
            let bytes = encode_bytes(chinese, enc).unwrap();
            assert!(!bytes.starts_with(b"&#"));
            assert_eq!(decode_bytes(&bytes, enc), chinese);
        }
        assert_eq!(
            encode_bytes("中文", FileEncoding::Gbk).unwrap(),
            vec![0xD6, 0xD0, 0xCE, 0xC4]
        );

        let text = "中文🌸注释🌸";
        let conflict = encode_bytes(text, FileEncoding::Gbk).unwrap_err();
        assert_eq!(conflict.total, 2);
        assert_eq!(conflict.chars, vec![('🌸', 2)]);
        let description = conflict.display_list(5);
        assert!(description.contains("🌸"));
        assert!(description.contains("U+1F338"));
        assert!(!description.contains("&#"));
        // encoding_rs itself substitutes numeric references unless checked.
        assert!(encoding_rs::GBK.encode(text).2);

        let gb18030 = encode_bytes(text, FileEncoding::Gb18030).unwrap();
        assert_eq!(decode_bytes(&gb18030, FileEncoding::Gb18030), text);
        let unmappable = encode_bytes("a\u{E5E5}b", FileEncoding::Gb18030).unwrap_err();
        assert_eq!(unmappable.total, 1);
        assert_eq!(unmappable.chars, vec![('\u{E5E5}', 1)]);
    }

    #[test]
    fn detects_decodes_and_encodes_multibyte_encodings() {
        let sample = "你好 Open-DevEco";
        for enc in FileEncoding::ALL {
            if enc == FileEncoding::Iso88591 {
                assert!(encode_bytes(sample, enc).is_err());
                continue;
            }
            let bytes = encode_bytes(sample, enc).expect("sample is representable");
            if matches!(
                enc,
                FileEncoding::Utf8
                    | FileEncoding::Utf8Bom
                    | FileEncoding::Utf16Le
                    | FileEncoding::Utf16Be
            ) {
                assert_eq!(detect_encoding(&bytes), enc);
            }
            let decoded = decode_bytes(&bytes, enc);
            assert_eq!(decoded.strip_prefix('\u{feff}').unwrap_or(&decoded), sample);
        }
        let gbk = encode_bytes("中文注释", FileEncoding::Gbk).unwrap();
        assert_eq!(detect_encoding(&gbk), FileEncoding::Gb18030);
        assert_eq!(decode_bytes(&gbk, FileEncoding::Gbk), "中文注释");
        let latin1 = vec![b'h', b'i', 0xE9];
        assert_eq!(decode_bytes(&latin1, FileEncoding::Iso88591), "hié");
    }

    #[test]
    fn iso_8859_1_round_trips_representable_text_and_reports_conflicting_chars() {
        let latin = "café résumé ÿ";
        let bytes = encode_bytes(latin, FileEncoding::Iso88591).unwrap();
        assert_eq!(bytes, b"caf\xE9 r\xE9sum\xE9 \xFF");
        assert_eq!(decode_bytes(&bytes, FileEncoding::Iso88591), latin);

        let mixed = "café 测试中文 测试";
        let problem = encode_bytes(mixed, FileEncoding::Iso88591).unwrap_err();
        assert_eq!(problem.total, 6);
        assert_eq!(
            problem.chars,
            vec![('测', 2), ('试', 2), ('中', 1), ('文', 1)]
        );
        let listed = problem.display_list(2);
        assert!(listed.contains("测 (U+6D4B) ×2"));
        assert!(listed.contains("试 (U+8BD5) ×2"));
        assert!(listed.contains("+2"));
        assert!(!listed.contains('?'));

        // Failing ISO-8859-1 encoding does not destroy the text; UTF-8 keeps
        // every character for a lossless save/reopen round trip.
        let bytes = encode_bytes(mixed, FileEncoding::Utf8).unwrap();
        assert_eq!(decode_bytes(&bytes, FileEncoding::Utf8), mixed);
        assert_eq!(detect_encoding(&bytes), FileEncoding::Utf8);
    }

    #[test]
    fn checked_decode_reports_invalid_bytes_and_keeps_valid_text_lossless() {
        let invalid = [0xFF, 0xCC, 0xFF, 0x41, 0x42, 0x43];
        let (decoded, loss) = decode_bytes_checked(&invalid, FileEncoding::Utf8);
        assert_eq!(decoded, "\u{fffd}\u{fffd}\u{fffd}ABC");
        assert_eq!(decoded, decode_bytes(&invalid, FileEncoding::Utf8));
        let loss = loss.expect("invalid UTF-8 must report loss");
        assert_eq!(loss.replacements, 3);
        assert_eq!(
            loss.invalid,
            vec![
                InvalidBytes {
                    offset: 0,
                    bytes: vec![0xFF],
                },
                InvalidBytes {
                    offset: 1,
                    bytes: vec![0xCC],
                },
                InvalidBytes {
                    offset: 2,
                    bytes: vec![0xFF],
                },
            ]
        );
        assert_eq!(loss.display_detail(2), "0x000000: FF, 0x000001: CC, +1");

        let valid = "你好 Open-DevEco".as_bytes();
        let (decoded, loss) = decode_bytes_checked(valid, FileEncoding::Utf8);
        assert_eq!(decoded, "你好 Open-DevEco");
        assert!(loss.is_none());
        let (decoded, loss) = decode_bytes_checked(b"plain\n", FileEncoding::Utf8Bom);
        assert_eq!(decoded, "\u{feff}plain\n");
        assert!(loss.is_none());

        // Legacy and UTF-16 decoders report malformed sequences without
        // losing the text around them.
        let (decoded, loss) = decode_bytes_checked(&[0x81], FileEncoding::Gbk);
        assert_eq!(decoded, "\u{fffd}");
        let loss = loss.expect("incomplete GBK lead must report loss");
        assert_eq!(loss.replacements, 1);
        assert_eq!(loss.invalid[0].bytes, vec![0x81]);
        let (decoded, loss) = decode_bytes_checked(&[0x41, 0x00, 0x42], FileEncoding::Utf16Le);
        assert_eq!(decoded, "A\u{fffd}");
        let loss = loss.expect("odd UTF-16 byte must report loss");
        assert_eq!(loss.replacements, 1);
        assert_eq!(loss.invalid[0].offset, 2);
        assert_eq!(loss.invalid[0].bytes, vec![0x42]);
        let (decoded, loss) = decode_bytes_checked(&[0xFF, 0x41], FileEncoding::Iso88591);
        assert_eq!(decoded, "ÿA");
        assert!(loss.is_none());
    }
}

#[cfg(test)]
mod encoding_rule_tests {
    use super::*;
    use open_deveco_core::model::FileEncodingRule;

    fn rule(pattern: &str, encoding: FileEncoding) -> FileEncodingRule {
        FileEncodingRule {
            pattern: pattern.into(),
            encoding,
        }
    }

    #[test]
    fn wildcard_rules_match_multi_segment_suffixes_without_broadening() {
        let root = std::path::Path::new("/workspace");
        let declarations = [rule("*.d.ts", FileEncoding::Gbk)];
        for path in [
            "/workspace/entry/src/Main.d.ts",
            "/workspace/types/Index.D.TS",
        ] {
            assert_eq!(
                encoding_rule_for(&declarations, root, std::path::Path::new(path)),
                Some(FileEncoding::Gbk),
                "{path}"
            );
        }
        for path in [
            "/workspace/entry/src/Main.ts",
            "/workspace/entry/src/Main.d.ets",
            "/workspace/entry/src/Main.d.ts.bak",
            "/workspace/entry/src/d.ts",
            "/workspace/entry/src/Main.tsx",
        ] {
            assert_eq!(
                encoding_rule_for(&declarations, root, std::path::Path::new(path)),
                None,
                "{path}"
            );
        }

        let arkts_declarations = [rule("*.d.ets", FileEncoding::Utf16Le)];
        for path in [
            "/workspace/entry/src/Main.d.ets",
            "/workspace/types/INDEX.D.ETS",
        ] {
            assert_eq!(
                encoding_rule_for(&arkts_declarations, root, std::path::Path::new(path)),
                Some(FileEncoding::Utf16Le),
                "{path}"
            );
        }
        for path in [
            "/workspace/entry/src/Main.ets",
            "/workspace/entry/src/Main.d.ts",
            "/workspace/entry/src/Main.d.ets.bak",
        ] {
            assert_eq!(
                encoding_rule_for(&arkts_declarations, root, std::path::Path::new(path)),
                None,
                "{path}"
            );
        }

        // A single-segment rule still matches declaration files as before,
        // while remaining bounded to files ending in `.ts`.
        let typescript = [rule("*.ts", FileEncoding::Gb18030)];
        for path in [
            "/workspace/entry/src/Main.ts",
            "/workspace/entry/src/Main.d.ts",
            "/workspace/types/INDEX.TS",
        ] {
            assert_eq!(
                encoding_rule_for(&typescript, root, std::path::Path::new(path)),
                Some(FileEncoding::Gb18030),
                "{path}"
            );
        }
        for path in [
            "/workspace/entry/src/Main.ets",
            "/workspace/entry/src/Main.tsx",
            "/workspace/entry/src/Main.ts.bak",
        ] {
            assert_eq!(
                encoding_rule_for(&typescript, root, std::path::Path::new(path)),
                None,
                "{path}"
            );
        }

        // Rules stay ordered: a specific declaration rule must precede `*.ts`
        // to win for declaration files.
        let specific_first = [
            rule("*.d.ts", FileEncoding::Gbk),
            rule("*.ts", FileEncoding::Utf8Bom),
        ];
        assert_eq!(
            encoding_rule_for(
                &specific_first,
                root,
                std::path::Path::new("/workspace/Main.d.ts")
            ),
            Some(FileEncoding::Gbk)
        );
        assert_eq!(
            encoding_rule_for(
                &specific_first,
                root,
                std::path::Path::new("/workspace/Main.ts")
            ),
            Some(FileEncoding::Utf8Bom)
        );
        let general_first = [
            rule("*.ts", FileEncoding::Utf8Bom),
            rule("*.d.ts", FileEncoding::Gbk),
        ];
        assert_eq!(
            encoding_rule_for(
                &general_first,
                root,
                std::path::Path::new("/workspace/Main.d.ts")
            ),
            Some(FileEncoding::Utf8Bom)
        );
    }

    #[test]
    fn encoding_for_resolves_multi_segment_suffix_rules() {
        let root = std::path::Path::new("/workspace");
        let mut state = IdeState::default();
        state.project.root = root.to_path_buf();
        state.preferences.editor_options.file_encodings = vec![
            rule("*.d.ts", FileEncoding::Gbk),
            rule("*.d.ets", FileEncoding::Utf16Le),
            rule("*.ts", FileEncoding::Utf8Bom),
        ];
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.d.ts")),
            FileEncoding::Gbk
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.d.ets")),
            FileEncoding::Utf16Le
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.ts")),
            FileEncoding::Utf8Bom
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.ets")),
            FileEncoding::Utf8
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/MAIN.D.TS")),
            FileEncoding::Gbk
        );

        // Without a declaration-specific rule, `*.ts` still applies to both
        // ordinary TypeScript files and declaration files.
        state.preferences.editor_options.file_encodings = vec![rule("*.ts", FileEncoding::Gb18030)];
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.d.ts")),
            FileEncoding::Gb18030
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.ts")),
            FileEncoding::Gb18030
        );
        assert_eq!(
            encoding_for(&state, &root.join("entry/src/Main.ets")),
            FileEncoding::Utf8
        );
    }

    #[test]
    fn exact_relative_rules_only_match_from_the_project_root() {
        let root = std::path::Path::new("/workspace");
        let rules = vec![rule("entry/src/Main.ets", FileEncoding::Gbk)];
        assert_eq!(
            encoding_rule_for(
                &rules,
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Gbk)
        );
        assert_eq!(
            encoding_rule_for(
                &rules,
                root,
                std::path::Path::new("/workspace/other/entry/src/Main.ets")
            ),
            None
        );
        // Normalized spellings address the same root-relative file.
        assert_eq!(
            encoding_rule_for(
                &[rule("./entry\\src\\Main.ets", FileEncoding::Gbk)],
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Gbk)
        );
        assert_eq!(
            encoding_rule_for(
                &rules,
                root,
                std::path::Path::new("/external/entry/src/Main.ets")
            ),
            None
        );
        assert_eq!(
            encoding_rule_for(
                &rules,
                std::path::Path::new(""),
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            None
        );
    }

    #[test]
    fn directory_prefix_rules_only_match_from_the_project_root() {
        let root = std::path::Path::new("/workspace");
        let rules = vec![
            rule("entry/src", FileEncoding::Utf16Le),
            rule("legacy/*", FileEncoding::Iso88591),
        ];
        for matched in [
            "/workspace/entry/src/Main.ets",
            "/workspace/entry/src/sub/Other.ets",
        ] {
            assert_eq!(
                encoding_rule_for(&rules, root, std::path::Path::new(matched)),
                Some(FileEncoding::Utf16Le),
                "{matched}"
            );
        }
        for unmatched in [
            "/workspace/other/entry/src/Main.ets",
            "/workspace/other/entry/src",
            "/workspace/entry/src2/Main.ets",
        ] {
            assert_eq!(
                encoding_rule_for(&rules, root, std::path::Path::new(unmatched)),
                None,
                "{unmatched}"
            );
        }
        assert_eq!(
            encoding_rule_for(
                &rules,
                root,
                std::path::Path::new("/workspace/legacy/a.txt")
            ),
            Some(FileEncoding::Iso88591)
        );
        assert_eq!(
            encoding_rule_for(
                &rules,
                root,
                std::path::Path::new("/workspace/other/legacy/a.txt")
            ),
            None
        );
        // A trailing slash is accepted as the same directory prefix.
        assert_eq!(
            encoding_rule_for(
                &[rule("entry/src/", FileEncoding::Utf16Le)],
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Utf16Le)
        );
    }

    #[test]
    fn absolute_rules_match_files_and_directories_on_the_full_path() {
        let root = std::path::Path::new("/workspace");
        let file_rules = vec![rule("/workspace/entry/src/Main.ets", FileEncoding::Gbk)];
        assert_eq!(
            encoding_rule_for(
                &file_rules,
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Gbk)
        );
        assert_eq!(
            encoding_rule_for(
                &file_rules,
                root,
                std::path::Path::new("/workspace/other/entry/src/Main.ets")
            ),
            None
        );
        let dir_rules = vec![rule("/workspace/entry/src", FileEncoding::Utf16Le)];
        assert_eq!(
            encoding_rule_for(
                &dir_rules,
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Utf16Le)
        );
        assert_eq!(
            encoding_rule_for(
                &dir_rules,
                root,
                std::path::Path::new("/workspace/other/entry/src/Main.ets")
            ),
            None
        );
        // Absolute rules also apply to files outside the current project.
        let outside = vec![rule("/external/entry/src/Main.ets", FileEncoding::Iso88591)];
        assert_eq!(
            encoding_rule_for(
                &outside,
                root,
                std::path::Path::new("/external/entry/src/Main.ets")
            ),
            Some(FileEncoding::Iso88591)
        );
    }

    #[test]
    fn wildcard_rules_keep_matching_nested_files() {
        let root = std::path::Path::new("/workspace");
        let rules = vec![rule("*.ets", FileEncoding::Gbk)];
        for matched in [
            "/workspace/Main.ets",
            "/workspace/entry/src/Main.ets",
            "/workspace/other/entry/src/Main.ets",
            "/workspace/entry/src/Main.ETS",
        ] {
            assert_eq!(
                encoding_rule_for(&rules, root, std::path::Path::new(matched)),
                Some(FileEncoding::Gbk),
                "{matched}"
            );
        }
        for unmatched in [
            "/workspace/Main.ets.bak",
            "/workspace/Main.ts",
            "/workspace/ets",
        ] {
            assert_eq!(
                encoding_rule_for(&rules, root, std::path::Path::new(unmatched)),
                None,
                "{unmatched}"
            );
        }
        let scoped = vec![rule("entry/src/*.ets", FileEncoding::Utf16Le)];
        assert_eq!(
            encoding_rule_for(
                &scoped,
                root,
                std::path::Path::new("/workspace/entry/src/Main.ets")
            ),
            Some(FileEncoding::Utf16Le)
        );
        assert_eq!(
            encoding_rule_for(
                &scoped,
                root,
                std::path::Path::new("/workspace/other/entry/src/Main.ets")
            ),
            None
        );
    }

    #[test]
    fn rules_preserve_order_and_skip_invalid_patterns() {
        let root = std::path::Path::new("/workspace");
        let file = std::path::Path::new("/workspace/entry/src/Main.ets");
        let rules = vec![
            rule("   ", FileEncoding::Gb18030),
            rule("../entry/src/Main.ets", FileEncoding::Gb18030),
            rule("entry/[*.ets", FileEncoding::Gb18030),
            rule("entry/src/Main.ets", FileEncoding::Utf16Le),
            rule("*.ets", FileEncoding::Gbk),
        ];
        assert_eq!(
            encoding_rule_for(&rules, root, file),
            Some(FileEncoding::Utf16Le)
        );
        let reversed = vec![
            rule("*.ets", FileEncoding::Gbk),
            rule("entry/src/Main.ets", FileEncoding::Utf16Le),
        ];
        assert_eq!(
            encoding_rule_for(&reversed, root, file),
            Some(FileEncoding::Gbk)
        );
    }

    #[test]
    fn effective_encoding_combines_manual_rules_bom_and_disk_state() {
        let root = std::path::Path::new("/workspace");
        let path = root.join("active.ets");
        let mut state = IdeState::default();
        state.project.root = root.to_path_buf();
        state.files.push(FileEntry {
            full_path: path.clone(),
            path: "active.ets".into(),
            display_name: "active.ets".into(),
            language: LanguageId::ArkTs,
            content: Some("中文\n".into()),
            dirty: false,
            pinned: false,
        });
        state.preferences.editor_options.file_encodings = vec![FileEncodingRule {
            pattern: "*.ets".into(),
            encoding: FileEncoding::Gbk,
        }];
        assert_eq!(encoding_for(&state, &path), FileEncoding::Gbk);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Gbk);

        // A rule change updates the effective target immediately while disk
        // keeps the encoding last read from or written to it.
        state.formats.entry(path.clone()).or_default().disk_encoding = Some(FileEncoding::Utf8);
        assert_eq!(encoding_for(&state, &path), FileEncoding::Gbk);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Utf8);
        state.preferences.editor_options.file_encodings = vec![FileEncodingRule {
            pattern: "*.ets".into(),
            encoding: FileEncoding::Utf16Le,
        }];
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf16Le);
        assert_eq!(disk_encoding_for(&state, &path), FileEncoding::Utf8);

        // An explicit single-file override wins over any matching rule.
        state.formats.entry(path.clone()).or_default().encoding = Some(FileEncoding::Utf8);
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf8);

        // Without overrides or rules the BOM state of the buffer decides.
        state.formats.remove(&path);
        state.preferences.editor_options.file_encodings.clear();
        state.files[0].content = Some("\u{feff}中文\n".into());
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf8Bom);
        assert_eq!(
            normalize_for_disk("\u{feff}中文\n", FileEncoding::Utf8).as_deref(),
            Some("中文\n")
        );
        assert_eq!(
            normalize_for_disk("中文\n", FileEncoding::Utf8Bom).as_deref(),
            Some("\u{feff}中文\n")
        );
        assert!(normalize_for_disk("中文\n", FileEncoding::Utf8).is_none());

        // A matching rule overrides the content BOM fallback.
        state.preferences.editor_options.file_encodings = vec![FileEncodingRule {
            pattern: "*.ets".into(),
            encoding: FileEncoding::Utf8,
        }];
        assert_eq!(encoding_for(&state, &path), FileEncoding::Utf8);
    }

    #[test]
    fn normalized_encoding_patterns_follow_matching_normalization() {
        assert_eq!(
            normalized_encoding_pattern("  *.ets \t"),
            Some("*.ets".into())
        );
        assert_eq!(
            normalized_encoding_pattern("./entry//src/"),
            Some("entry/src".into())
        );
        assert_eq!(
            normalized_encoding_pattern("entry\\src\\"),
            Some("entry/src".into())
        );
        assert_eq!(normalized_encoding_pattern("  "), None);
        assert_eq!(normalized_encoding_pattern("../outside"), None);
        assert_eq!(
            normalized_encoding_pattern("C:\\Project\\"),
            Some("C:/Project".into())
        );
        assert_eq!(normalized_encoding_pattern("/abs/"), Some("/abs".into()));
    }

    #[test]
    fn encoding_rule_conflicts_flag_unreachable_targets_only() {
        let rules = vec![
            rule("*.ets", FileEncoding::Gbk),
            rule("  *.ets  ", FileEncoding::Gbk),
            rule("*.ets", FileEncoding::Utf16Le),
            rule("./entry//src/", FileEncoding::Utf8),
            rule("entry\\src", FileEncoding::Gbk),
            rule("*.d.ets", FileEncoding::Utf16Le),
            rule("*.ets", FileEncoding::Utf16Le),
        ];
        let conflicts = encoding_rule_conflicts(&rules);
        assert_eq!(conflicts.len(), rules.len());
        assert!(conflicts[0].is_none());
        assert!(conflicts[1].is_none());
        assert_eq!(
            conflicts[2],
            Some(EncodingRuleConflict {
                earlier: 0,
                pattern: "*.ets".into(),
                earlier_encoding: FileEncoding::Gbk,
            })
        );
        assert!(conflicts[3].is_none());
        assert_eq!(
            conflicts[4],
            Some(EncodingRuleConflict {
                earlier: 3,
                pattern: "entry/src".into(),
                earlier_encoding: FileEncoding::Utf8,
            })
        );
        assert!(conflicts[5].is_none());
        assert_eq!(conflicts[6].as_ref().unwrap().earlier, 0);

        let ordered = vec![
            rule("*.d.ts", FileEncoding::Gbk),
            rule("*.ts", FileEncoding::Utf8Bom),
            rule("*.d.ts", FileEncoding::Gbk),
            rule("C:\\Project\\*.ets", FileEncoding::Utf8),
            rule("c:/Project/*.ets", FileEncoding::Gbk),
        ];
        let conflicts = encoding_rule_conflicts(&ordered);
        assert!(conflicts[..4].iter().all(Option::is_none));
        assert_eq!(
            conflicts[4],
            Some(EncodingRuleConflict {
                earlier: 3,
                pattern: "C:/Project/*.ets".into(),
                earlier_encoding: FileEncoding::Utf8,
            })
        );

        let invalid = vec![
            rule("  ", FileEncoding::Gbk),
            rule("", FileEncoding::Utf16Le),
            rule("../escape", FileEncoding::Gbk),
            rule("../escape", FileEncoding::Utf16Le),
        ];
        assert!(
            encoding_rule_conflicts(&invalid)
                .iter()
                .all(Option::is_none)
        );
    }
}

#[cfg(test)]
mod indent_resolution_tests {
    use super::*;
    use open_deveco_core::model::{DEFAULT_TAB_WIDTH, LanguageStyle};
    use open_deveco_core::{EditorConfigOptions, IndentStyle, LanguageId};

    fn default_preferences() -> open_deveco_core::IdePreferences {
        open_deveco_core::IdePreferences::default()
    }

    fn language_style(width: u8, spaces: bool) -> LanguageStyle {
        LanguageStyle {
            tab_width: width,
            spaces,
            ..Default::default()
        }
    }

    #[test]
    fn resolves_file_override_language_editorconfig_detection_and_default() {
        let four_space = "class A {\n    fun f() {\n        return;\n    }\n}\n";
        let tabs = "class A {\n\tfun f() {\n\t\treturn;\n\t}\n}\n";
        let mut prefs = default_preferences();
        let plain = EditorConfigOptions::default();

        let detected = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            plain.clone(),
        );
        assert_eq!(
            detected,
            IndentResolution {
                width: 4,
                spaces: true,
                source: IndentSource::Detected,
            }
        );
        let detected_tabs =
            resolve_indent(&prefs, LanguageId::ArkTs, Some(tabs), None, plain.clone());
        assert_eq!(
            detected_tabs,
            IndentResolution {
                width: u32::from(DEFAULT_TAB_WIDTH),
                spaces: false,
                source: IndentSource::Detected,
            }
        );
        let insufficient = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some("single line\n"),
            None,
            plain.clone(),
        );
        assert_eq!(insufficient.source, IndentSource::Default);
        assert_eq!((insufficient.width, insufficient.spaces), (2, true));

        let manual = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            Some((2, false)),
            plain.clone(),
        );
        assert_eq!(
            manual,
            IndentResolution {
                width: 2,
                spaces: false,
                source: IndentSource::FileOverride,
            }
        );

        let editorconfig = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            EditorConfigOptions {
                indent_style: Some(IndentStyle::Space),
                indent_size: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(
            editorconfig,
            IndentResolution {
                width: 2,
                spaces: true,
                source: IndentSource::EditorConfig,
            }
        );

        prefs.editor_options.code_style.arkts = Some(language_style(4, false));
        let editorconfig_over_language = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            EditorConfigOptions {
                indent_style: Some(IndentStyle::Space),
                indent_size: Some(2),
                ..Default::default()
            },
        );
        assert_eq!(
            editorconfig_over_language,
            IndentResolution {
                width: 2,
                spaces: true,
                source: IndentSource::EditorConfig,
            }
        );

        prefs.editor_options.code_style.arkts = Some(language_style(2, true));
        let language = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            plain.clone(),
        );
        assert_eq!(language.source, IndentSource::Language);
        assert_eq!((language.width, language.spaces), (2, true));

        prefs.editor_options.detect_indent = false;
        let disabled = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            plain.clone(),
        );
        assert_eq!(disabled.source, IndentSource::Language);

        prefs.editor_options.code_style.arkts = None;
        prefs.editor_options.detect_indent = true;
        prefs.tab_width = 3;
        prefs.spaces = false;
        let global = resolve_indent(
            &prefs,
            LanguageId::ArkTs,
            Some(four_space),
            None,
            plain.clone(),
        );
        assert_eq!(
            global,
            IndentResolution {
                width: 3,
                spaces: false,
                source: IndentSource::GlobalSettings,
            }
        );

        prefs = default_preferences();
        prefs.editor_options.detect_indent = false;
        let fallback = resolve_indent(&prefs, LanguageId::ArkTs, Some(four_space), None, plain);
        assert_eq!(fallback.source, IndentSource::Default);
        assert_eq!((fallback.width, fallback.spaces), (2, true));
    }
}

#[cfg(test)]
mod reload_tests {
    use super::*;
    use crate::store::AppScreen;
    use std::sync::Mutex;

    static RELOAD_TEST_ROOT: Mutex<Option<PathBuf>> = Mutex::new(None);

    struct ClearRoot;
    impl Drop for ClearRoot {
        fn drop(&mut self) {
            *RELOAD_TEST_ROOT.lock().unwrap() = None;
        }
    }

    fn seed(
        root: &std::path::Path,
        files: Vec<(PathBuf, &'static str, bool)>,
        active: usize,
        formats: Vec<(PathBuf, FileEncoding)>,
    ) {
        super::super::editor::clear_disk_sync();
        state().update(|s| {
            s.screen = AppScreen::Workspace;
            s.project.root = root.to_path_buf();
            s.files = files
                .iter()
                .map(|(path, content, dirty)| {
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("file")
                        .to_owned();
                    FileEntry {
                        full_path: path.clone(),
                        path: name.clone().into(),
                        display_name: name.into(),
                        language: LanguageId::ArkTs,
                        content: Some((*content).to_owned().into()),
                        dirty: *dirty,
                        pinned: false,
                    }
                })
                .collect();
            s.open_tabs = (0..s.files.len()).collect();
            s.active_file_index = (!s.files.is_empty()).then_some(active);
            s.groups = Default::default();
            s.formats.clear();
            for (path, encoding) in &formats {
                s.formats.entry(path.clone()).or_default().encoding = Some(*encoding);
            }
        });
        cancel_encoding_reload();
    }

    fn status_text() -> String {
        crate::store::status_message().to_string()
    }

    fn assert_reload_error(error: &str, file: &str, reason: &str) {
        assert!(
            error.contains(file),
            "error should identify {file}: {error}"
        );
        assert!(
            error.contains("Could not reload"),
            "error should say reload failed: {error}"
        );
        assert!(
            error.contains(reason),
            "error should explain {reason}: {error}"
        );
    }

    fn run_store_checks() {
        let root = RELOAD_TEST_ROOT
            .lock()
            .unwrap()
            .clone()
            .expect("reload store test root");
        let a_path = root.join("A.ets");
        let b_path = root.join("B.ets");

        // OS errors get a friendly reason while keeping the underlying detail.
        let not_found = reload_io_failed(
            "A.ets",
            &std::io::Error::new(std::io::ErrorKind::NotFound, "gone"),
        );
        assert_reload_error(&not_found, "A.ets", "File not found");
        assert!(not_found.contains("gone"));
        let denied = reload_io_failed(
            "A.ets",
            &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "locked"),
        );
        assert_reload_error(&denied, "A.ets", "Permission denied");
        assert!(denied.contains("locked"));
        let not_open = EncodingReloadError::NotOpen.message("A.ets");
        assert!(not_open.contains("A.ets") && not_open.contains("no longer open"));

        // Dirty reload prompts; cancel and read failures preserve content,
        // dirty state and encoding options.
        std::fs::write(&a_path, "disk\n").unwrap();
        seed(
            &root,
            vec![(a_path.clone(), "unsaved\n", true)],
            0,
            Vec::new(),
        );
        reload_with_encoding_blocking(FileEncoding::Gbk);
        let prompt = encoding_reload_prompt().expect("dirty reload must prompt");
        assert_eq!(
            prompt.target,
            EncodingReloadTarget::Encoding(FileEncoding::Gbk)
        );
        assert_eq!(prompt.file, "A.ets");
        assert!(encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("unsaved\n"));
            assert!(s.files[0].dirty);
            assert!(!s.formats.contains_key(&a_path));
        });
        cancel_encoding_reload();
        assert!(!encoding_reload_open());

        std::fs::remove_file(&a_path).unwrap();
        reload_auto_encoding_blocking();
        assert_eq!(
            encoding_reload_prompt().unwrap().target,
            EncodingReloadTarget::Auto
        );
        resolve_encoding_reload_blocking(false);
        let prompt = encoding_reload_prompt().expect("read failure keeps prompt");
        let error = prompt.error.expect("read failure reports error");
        assert_reload_error(&error, "A.ets", "File not found");
        assert_reload_error(&status_text(), "A.ets", "File not found");
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("unsaved\n"));
            assert!(s.files[0].dirty);
            assert!(!s.formats.contains_key(&a_path));
        });
        cancel_encoding_reload();

        reload_auto_encoding_blocking();
        resolve_encoding_reload_blocking(true);
        let prompt = encoding_reload_prompt().expect("failed pre-read keeps prompt");
        let error = prompt.error.expect("failed pre-read reports error");
        assert_reload_error(&error, "A.ets", "File not found");
        assert_reload_error(&status_text(), "A.ets", "File not found");
        assert!(!a_path.exists());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("unsaved\n"));
            assert!(s.files[0].dirty);
            assert!(!s.formats.contains_key(&a_path));
        });

        // Restoring the file lets the still-open prompt complete the reload.
        std::fs::write(&a_path, "unsaved\n").unwrap();
        resolve_encoding_reload_blocking(true);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("unsaved\n"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf8)
            );
        });
        assert!(status_text().contains("Reload"));
        cancel_encoding_reload();

        // Clean reloads report read failures with the file and reason while
        // preserving the buffer, encoding selection and clean state.
        std::fs::write(
            &a_path,
            encode_bytes("clean\n", FileEncoding::Utf16Le).unwrap(),
        )
        .unwrap();
        seed(
            &root,
            vec![(a_path.clone(), "clean\n", false)],
            0,
            vec![(a_path.clone(), FileEncoding::Utf16Le)],
        );
        std::fs::remove_file(&a_path).unwrap();
        reload_with_encoding_blocking(FileEncoding::Gbk);
        assert!(!encoding_reload_open());
        assert_reload_error(&status_text(), "A.ets", "File not found");
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("clean\n"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf16Le)
            );
        });
        state().update(|s| s.status_message = super::super::StatusText::Key("status.ready"));
        reload_auto_encoding_blocking();
        assert!(!encoding_reload_open());
        assert_reload_error(&status_text(), "A.ets", "File not found");
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("clean\n"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf16Le)
            );
        });

        // An unreadable path (here a directory) is reported and leaves state
        // intact; restoring a readable file recovers both manual and auto loads.
        std::fs::create_dir(&a_path).unwrap();
        reload_with_encoding_blocking(FileEncoding::Gbk);
        let error = status_text();
        assert!(
            error.contains("A.ets"),
            "error should identify A.ets: {error}"
        );
        assert!(
            error.contains("Could not reload"),
            "error should report failure: {error}"
        );
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("clean\n"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf16Le)
            );
        });
        std::fs::remove_dir(&a_path).unwrap();
        std::fs::write(&a_path, encode_bytes("恢复\n", FileEncoding::Gbk).unwrap()).unwrap();
        reload_with_encoding_blocking(FileEncoding::Gbk);
        assert!(!encoding_reload_open());
        assert!(status_text().contains("Reload"));
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("恢复\n"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Gbk)
            );
        });
        state().update(|s| s.status_message = super::super::StatusText::Key("status.ready"));
        reload_auto_encoding_blocking();
        assert!(!encoding_reload_open());
        assert!(status_text().contains("Reload"));
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("恢复\n"));
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Gb18030)
            );
        });

        // Clean reloads still apply the chosen encoding and auto detection.
        std::fs::write(&a_path, encode_bytes("中文A\n", FileEncoding::Gbk).unwrap()).unwrap();
        seed(
            &root,
            vec![(a_path.clone(), "stale\n", false)],
            0,
            Vec::new(),
        );
        reload_with_encoding_blocking(FileEncoding::Gbk);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("中文A\n"));
            assert!(!s.files[0].dirty);
            let options = s.formats.get(&a_path).unwrap();
            assert_eq!(options.encoding, Some(FileEncoding::Gbk));
            assert_eq!(options.bom, Some(false));
        });
        std::fs::write(
            &a_path,
            encode_bytes("中文B\n", FileEncoding::Utf16Le).unwrap(),
        )
        .unwrap();
        reload_auto_encoding_blocking();
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("中文B\n"));
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf16Le)
            );
        });

        // Save and Reload writes with the current encoding, then reloads the
        // requested target without touching another tab.
        std::fs::write(&a_path, "oldA\n").unwrap();
        std::fs::write(&b_path, "B\n").unwrap();
        seed(
            &root,
            vec![
                (a_path.clone(), "EDIT\n", true),
                (b_path.clone(), "B\n", false),
            ],
            0,
            vec![(a_path.clone(), FileEncoding::Utf16Le)],
        );
        reload_with_encoding_blocking(FileEncoding::Utf16Le);
        assert_eq!(
            encoding_reload_prompt().unwrap().target,
            EncodingReloadTarget::Encoding(FileEncoding::Utf16Le)
        );
        resolve_encoding_reload_blocking(true);
        assert!(!encoding_reload_open());
        assert_eq!(
            std::fs::read(&a_path).unwrap(),
            encode_bytes("EDIT\n", FileEncoding::Utf16Le).unwrap()
        );
        assert_eq!(std::fs::read(&b_path).unwrap(), b"B\n");
        state().with_untracked(|s| {
            assert!(!s.files[0].dirty);
            assert_eq!(s.files[0].content.as_deref(), Some("EDIT\n"));
            assert_eq!(s.files[1].content.as_deref(), Some("B\n"));
            assert!(!s.files[1].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf16Le)
            );
            assert!(!s.formats.contains_key(&b_path));
        });

        // Discarding reloads every buffer entry showing the focused path.
        std::fs::write(
            &a_path,
            encode_bytes("discard\n", FileEncoding::Gbk).unwrap(),
        )
        .unwrap();
        seed(
            &root,
            vec![
                (a_path.clone(), "EDIT\n", true),
                (a_path.clone(), "EDIT\n", true),
            ],
            0,
            Vec::new(),
        );
        reload_with_encoding_blocking(FileEncoding::Gbk);
        resolve_encoding_reload_blocking(false);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            for file in &s.files {
                assert_eq!(file.content.as_deref(), Some("discard\n"));
                assert!(!file.dirty);
            }
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Gbk)
            );
        });

        // Auto detection reads BOM and bytes only: a misleading extension and
        // a matching per-file encoding rule must not override file content.
        let previous_rules =
            state().with_untracked(|s| s.preferences.editor_options.file_encodings.clone());
        state().update(|s| {
            s.preferences.editor_options.file_encodings =
                vec![open_deveco_core::model::FileEncodingRule {
                    pattern: "*.utf16".into(),
                    encoding: FileEncoding::Utf16Le,
                }];
        });
        let misleading = root.join("report.utf16");
        std::fs::write(
            &misleading,
            encode_bytes("内容C\n", FileEncoding::Gb18030).unwrap(),
        )
        .unwrap();
        seed(
            &root,
            vec![(misleading.clone(), "stale\n", false)],
            0,
            Vec::new(),
        );
        reload_auto_encoding_blocking();
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("内容C\n"));
            assert_eq!(
                s.formats.get(&misleading).unwrap().encoding,
                Some(FileEncoding::Gb18030)
            );
        });
        state().update(|s| {
            s.preferences.editor_options.file_encodings = previous_rules;
        });
        // Valid content still reloads directly without a mismatch dialog or
        // replacement notice.
        std::fs::write(&a_path, "valid\n").unwrap();
        seed(
            &root,
            vec![(a_path.clone(), "stale\n", false)],
            0,
            Vec::new(),
        );
        reload_with_encoding_blocking(FileEncoding::Utf8);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("valid\n"));
            assert!(!s.files[0].dirty);
        });
        let status = crate::store::status_message().to_string();
        assert!(status.contains("UTF-8"));
        assert!(!status.contains("invalid"));

        // Invalid UTF-8 reload never substitutes replacement characters until
        // the user explicitly accepts the loss.
        let invalid = [0xFF, 0xCC, 0xFF, 0x41, 0x42, 0x43];
        std::fs::write(&a_path, invalid).unwrap();
        seed(
            &root,
            vec![(a_path.clone(), "stale\n", false)],
            0,
            Vec::new(),
        );
        reload_with_encoding_blocking(FileEncoding::Utf8);
        let prompt = encoding_reload_prompt().expect("invalid UTF-8 must prompt");
        assert_eq!(
            prompt.target,
            EncodingReloadTarget::Encoding(FileEncoding::Utf8)
        );
        let mismatch = prompt.mismatch.expect("decode mismatch detail");
        assert_eq!(mismatch.encoding, FileEncoding::Utf8);
        assert_eq!(mismatch.loss.replacements, 3);
        assert_eq!(
            mismatch.loss.invalid,
            vec![
                InvalidBytes {
                    offset: 0,
                    bytes: vec![0xFF],
                },
                InvalidBytes {
                    offset: 1,
                    bytes: vec![0xCC],
                },
                InvalidBytes {
                    offset: 2,
                    bytes: vec![0xFF],
                },
            ]
        );
        assert!(
            mismatch
                .loss
                .display_detail(8)
                .contains("0x000000: FF, 0x000001: CC, 0x000002: FF")
        );
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("stale\n"));
            assert!(!s.files[0].dirty);
            assert!(!s.formats.contains_key(&a_path));
        });
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);
        cancel_encoding_reload();
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("stale\n"));
            assert!(!s.files[0].dirty);
        });
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);

        // Choosing another encoding reloads losslessly and leaves disk alone.
        reload_with_encoding_blocking(FileEncoding::Utf8);
        assert!(encoding_reload_open());
        retry_encoding_reload_blocking(FileEncoding::Iso88591);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("ÿÌÿABC"));
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Iso88591)
            );
        });
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);
        let status = crate::store::status_message().to_string();
        assert!(status.contains("ISO-8859-1"));
        assert!(!status.contains("invalid"));

        // Explicit lossy reload shows replacements in the buffer, reports the
        // loss in the status bar, and never writes replacements to disk.
        reload_with_encoding_blocking(FileEncoding::Utf8);
        assert!(encoding_reload_prompt().unwrap().mismatch.is_some());
        accept_lossy_encoding_reload_blocking();
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(
                s.files[0].content.as_deref(),
                Some("\u{fffd}\u{fffd}\u{fffd}ABC")
            );
            assert!(!s.files[0].dirty);
            assert_eq!(
                s.formats.get(&a_path).unwrap().encoding,
                Some(FileEncoding::Utf8)
            );
        });
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);
        let status = crate::store::status_message().to_string();
        assert!(status.contains("UTF-8"));
        assert!(status.contains("3 invalid sequence(s) replaced"));

        // A dirty buffer with a pending conversion keeps its text, dirty flag
        // and encoding options when a mismatch is cancelled or retried.
        seed(&root, vec![(a_path.clone(), "EDIT\n", true)], 0, Vec::new());
        state().update(|s| {
            let opts = s.formats.entry(a_path.clone()).or_default();
            opts.encoding = Some(FileEncoding::Utf16Le);
            opts.bom = Some(false);
            opts.persisted_encoding = Some(FileEncoding::Utf8);
            opts.encoding_only_dirty = true;
        });
        reload_with_encoding_blocking(FileEncoding::Utf8);
        assert!(encoding_reload_prompt().unwrap().mismatch.is_none());
        resolve_encoding_reload_blocking(false);
        let prompt = encoding_reload_prompt().expect("mismatch keeps the dialog open");
        assert!(prompt.mismatch.is_some());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("EDIT\n"));
            assert!(s.files[0].dirty);
            let opts = s.formats.get(&a_path).unwrap();
            assert_eq!(opts.encoding, Some(FileEncoding::Utf16Le));
            assert_eq!(opts.persisted_encoding, Some(FileEncoding::Utf8));
            assert!(opts.encoding_only_dirty);
        });
        cancel_encoding_reload();
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("EDIT\n"));
            assert!(s.files[0].dirty);
            let opts = s.formats.get(&a_path).unwrap();
            assert_eq!(opts.encoding, Some(FileEncoding::Utf16Le));
            assert_eq!(opts.persisted_encoding, Some(FileEncoding::Utf8));
            assert!(opts.encoding_only_dirty);
        });

        reload_with_encoding_blocking(FileEncoding::Utf8);
        resolve_encoding_reload_blocking(false);
        assert!(encoding_reload_prompt().unwrap().mismatch.is_some());
        retry_encoding_reload_blocking(FileEncoding::Iso88591);
        assert!(!encoding_reload_open());
        state().with_untracked(|s| {
            assert_eq!(s.files[0].content.as_deref(), Some("ÿÌÿABC"));
            assert!(!s.files[0].dirty);
            let opts = s.formats.get(&a_path).unwrap();
            assert_eq!(opts.encoding, Some(FileEncoding::Iso88591));
            assert_eq!(opts.persisted_encoding, None);
            assert!(!opts.encoding_only_dirty);
        });
        assert_eq!(std::fs::read(&a_path).unwrap(), invalid);
    }

    #[component]
    fn StoreReloadHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let done = signal(false);
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Run Reload Checks",
                move || {
                    run_store_checks();
                    done.set(true);
                },
            ))
            .child(when(move || done.get(), || text("store-reload-ok")))
    }

    #[test]
    fn encoding_reload_protects_dirty_buffers_and_preserves_encoding_semantics()
    -> Result<(), String> {
        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        *RELOAD_TEST_ROOT.lock().unwrap() = Some(root);
        let _clear = ClearRoot;
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<StoreReloadHarness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Run Reload Checks")?;
        app.press("Run Reload Checks")?;
        app.wait_for("store-reload-ok")
    }

    #[derive(Default)]
    struct GateState {
        block: bool,
        entered: bool,
        released: bool,
    }

    struct ReadGate {
        state: Mutex<GateState>,
        cv: std::sync::Condvar,
    }

    impl ReadGate {
        fn new() -> Self {
            Self {
                state: Mutex::new(GateState::default()),
                cv: std::sync::Condvar::new(),
            }
        }
        fn enable(&self) {
            let mut state = self.state.lock().unwrap();
            state.block = true;
            state.entered = false;
            state.released = false;
        }
        fn entered(&self) -> bool {
            self.state.lock().unwrap().entered
        }
        fn release(&self) {
            let mut state = self.state.lock().unwrap();
            state.released = true;
            self.cv.notify_all();
        }
    }

    struct SnapshotProject {
        files: Mutex<HashMap<PathBuf, Vec<u8>>>,
        reads: std::sync::atomic::AtomicUsize,
        after_read: Mutex<Option<(PathBuf, Vec<u8>)>>,
        gate: std::sync::Arc<ReadGate>,
    }

    impl SnapshotProject {
        fn new() -> Self {
            Self {
                files: Mutex::new(HashMap::new()),
                reads: std::sync::atomic::AtomicUsize::new(0),
                after_read: Mutex::new(None),
                gate: std::sync::Arc::new(ReadGate::new()),
            }
        }
        fn reads(&self) -> usize {
            self.reads.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    impl open_deveco_core::ProjectService for SnapshotProject {
        fn name(&self) -> &'static str {
            "snapshot-counting-project"
        }
        fn detect_project(
            &self,
            root: &std::path::Path,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ProjectInfo> {
            Ok(open_deveco_core::ProjectInfo {
                arkui_x: None,
                name: "Snapshot".into(),
                root: root.to_path_buf(),
                bundle_name: None,
                modules: Vec::new(),
                products: Vec::new(),
                build_modes: Vec::new(),
            })
        }
        fn list_recent_projects(
            &self,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::RecentProjectRecord>> {
            Ok(Vec::new())
        }
        fn save_recent_project(
            &self,
            _: &open_deveco_core::ProjectInfo,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn list_project_files(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ProjectTreeItem>> {
            Ok(Vec::new())
        }
        fn read_project_file(
            &self,
            path: &std::path::Path,
        ) -> open_deveco_core::CoreResult<String> {
            let bytes = self
                .files
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or_else(|| {
                    open_deveco_core::CoreError::InvalidInput(format!("missing {}", path.display()))
                })?;
            Ok(String::from_utf8_lossy(&bytes).into_owned())
        }
        fn read_project_file_bytes(&self, path: &std::path::Path) -> std::io::Result<Vec<u8>> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            {
                let mut state = self.gate.state.lock().unwrap();
                if state.block {
                    state.entered = true;
                    self.gate.cv.notify_all();
                    while !state.released {
                        state = self.gate.cv.wait(state).unwrap();
                    }
                }
            }
            let bytes = self
                .files
                .lock()
                .unwrap()
                .get(path)
                .cloned()
                .ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("missing {}", path.display()),
                    )
                })?;
            if let Some((hook_path, replacement)) = self.after_read.lock().unwrap().take()
                && hook_path == path
            {
                self.files.lock().unwrap().insert(hook_path, replacement);
            }
            Ok(bytes)
        }
        fn write_project_file(
            &self,
            path: &std::path::Path,
            content: &str,
        ) -> open_deveco_core::CoreResult<()> {
            self.files
                .lock()
                .unwrap()
                .insert(path.to_path_buf(), content.as_bytes().to_vec());
            Ok(())
        }
        fn rename_project_file(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn create_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
            _: bool,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn delete_project_entry(
            &self,
            _: &std::path::Path,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn index_resources(
            &self,
            _: &std::path::Path,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::ResourceEntry>> {
            Ok(Vec::new())
        }
        fn extract_outline(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Vec<open_deveco_core::OutlineSymbol>> {
            Ok(Vec::new())
        }
        fn load_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn save_toolchain_settings(
            &self,
            _: &open_deveco_core::ToolchainSettings,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_ui_locale(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_ui_locale(&self, _: Option<&str>) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn load_log_level(&self) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
        fn save_log_level(
            &self,
            _: open_deveco_core::LogRecordLevel,
        ) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn detect_toolchain_settings(
            &self,
        ) -> open_deveco_core::CoreResult<open_deveco_core::ToolchainSettings> {
            Ok(Default::default())
        }
        fn watch_workspace(&self, _: &std::path::Path) -> open_deveco_core::CoreResult<()> {
            Ok(())
        }
        fn take_workspace_changed(&self) -> bool {
            false
        }
        fn resolve_resource(
            &self,
            _: &std::path::Path,
            _: &str,
        ) -> open_deveco_core::CoreResult<Option<String>> {
            Ok(None)
        }
    }

    #[derive(Clone)]
    struct AsyncReloadContext {
        root: PathBuf,
        a: PathBuf,
        b: PathBuf,
    }

    static ASYNC_RELOAD_CTX: Mutex<Option<AsyncReloadContext>> = Mutex::new(None);

    struct AsyncReloadGuard {
        _dir: tempfile::TempDir,
        previous_services: open_deveco_core::AppServices,
    }

    impl Drop for AsyncReloadGuard {
        fn drop(&mut self) {
            *ASYNC_RELOAD_CTX.lock().unwrap() = None;
            crate::services::set_app_services(self.previous_services.clone());
        }
    }

    fn async_summary(ctx: &AsyncReloadContext) -> String {
        state().with(|s| {
            let a = s.files.iter().find(|file| file.full_path == ctx.a);
            let b = s.files.iter().find(|file| file.full_path == ctx.b);
            let a_content = a
                .and_then(|file| file.content.as_deref())
                .unwrap_or("<none>")
                .trim_end();
            let b_content = b
                .and_then(|file| file.content.as_deref())
                .unwrap_or("<none>")
                .trim_end();
            let dirty = a.is_some_and(|file| file.dirty);
            let encoding = s.formats.get(&ctx.a).and_then(|options| options.encoding);
            format!(
                "A=[{a_content}] dirty={dirty} enc={encoding:?} B=[{b_content}] prompt={} active={} pending={}",
                encoding_reload_open(),
                s.active_file_index.unwrap_or(usize::MAX),
                encoding_reload_pending(),
            )
        })
    }

    #[component]
    fn AsyncReloadHarness() -> impl IntoElement {
        crate::projects::test_scope();
        crate::theme::apply_ide_theme();
        crate::i18n::init_i18n(crate::i18n::LanguageOption::En);
        crate::plugins::initialize();
        let ctx = ASYNC_RELOAD_CTX
            .lock()
            .unwrap()
            .clone()
            .expect("async reload context");
        let seed_ctx = ctx.clone();
        view()
            .size_full()
            .flex_col()
            .child(crate::controls::secondary_button(
                "Seed And Reload",
                move || {
                    seed(
                        &seed_ctx.root,
                        vec![
                            (seed_ctx.a.clone(), "stale\n", false),
                            (seed_ctx.b.clone(), "B\n", false),
                        ],
                        0,
                        Vec::new(),
                    );
                    reload_auto_encoding();
                },
            ))
            .child(crate::controls::secondary_button("Switch B", || {
                crate::store::select_file(1);
            }))
            .child(crate::controls::secondary_button("Edit A", || {
                crate::store::update_active_content("EDITED\n".into());
            }))
            .child(crate::controls::secondary_button(
                "Cancel Reload",
                cancel_encoding_reload,
            ))
            .child(
                view()
                    .test_id("async-summary")
                    .child(text(move || async_summary(&ctx))),
            )
    }

    fn start_async_reload_harness(
        project: std::sync::Arc<SnapshotProject>,
    ) -> (nsh_testing::Headless, AsyncReloadGuard) {
        let dir = tempfile::tempdir().unwrap();
        let root = open_deveco_core::path::normalize_workspace_path(dir.path());
        let a = root.join("A.ets");
        let b = root.join("B.ets");
        *ASYNC_RELOAD_CTX.lock().unwrap() = Some(AsyncReloadContext { root, a, b });
        let previous_services = crate::services::app_services();
        crate::services::set_app_services(open_deveco_core::AppServices {
            project,
            ..crate::services::test_services()
        });
        let config =
            nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<AsyncReloadHarness>());
        let mut app = nsh_testing::Headless::start(config).unwrap();
        app.wait_for("Seed And Reload").unwrap();
        (
            app,
            AsyncReloadGuard {
                _dir: dir,
                previous_services,
            },
        )
    }

    fn wait_for_summary(
        app: &mut nsh_testing::Headless,
        what: &str,
        needle: &'static str,
    ) -> Result<(), String> {
        app.wait_until(what, std::time::Duration::from_secs(5), move |screen| {
            screen.texts().iter().any(|text| text.contains(needle))
        })
    }

    #[test]
    fn auto_encoding_reload_reads_once_and_decodes_one_snapshot() -> Result<(), String> {
        let project = std::sync::Arc::new(SnapshotProject::new());
        let (mut app, _guard) = start_async_reload_harness(project.clone());
        let a = ASYNC_RELOAD_CTX.lock().unwrap().as_ref().unwrap().a.clone();
        let original = encode_bytes("中文\n", FileEncoding::Gbk).unwrap();
        let replacement = encode_bytes("changed\n", FileEncoding::Utf16Le).unwrap();
        project.files.lock().unwrap().insert(a.clone(), original);
        *project.after_read.lock().unwrap() = Some((a.clone(), replacement.clone()));

        app.press("Seed And Reload")?;
        wait_for_summary(
            &mut app,
            "single snapshot reload applied",
            "A=[中文] dirty=false enc=Some(Gb18030) B=[B] prompt=false active=0 pending=false",
        )?;
        assert_eq!(project.reads(), 1, "auto detection must read the file once");
        assert_eq!(
            project.files.lock().unwrap().get(&a),
            Some(&replacement),
            "the source changing after the read must not re-read or change the applied snapshot"
        );
        Ok(())
    }

    #[test]
    fn pending_encoding_reload_keeps_ui_responsive_and_drops_stale_tab_switch() -> Result<(), String>
    {
        let project = std::sync::Arc::new(SnapshotProject::new());
        let (mut app, _guard) = start_async_reload_harness(project.clone());
        let a = ASYNC_RELOAD_CTX.lock().unwrap().as_ref().unwrap().a.clone();
        // Large enough that a synchronous decode would noticeably block input.
        let large = encode_bytes(&"中文".repeat(200_000), FileEncoding::Gbk).unwrap();
        project.files.lock().unwrap().insert(a, large);
        project.gate.enable();

        app.press("Seed And Reload")?;
        app.wait_until(
            "encoding read in flight",
            std::time::Duration::from_secs(5),
            {
                let project = project.clone();
                move |_| project.gate.entered()
            },
        )?;
        wait_for_summary(&mut app, "reload pending", "A=[stale] dirty=false enc=None")?;
        app.press("Switch B")?;
        wait_for_summary(
            &mut app,
            "tab switch processed while read is blocked",
            "active=1 pending=true",
        )?;

        project.gate.release();
        wait_for_summary(
            &mut app,
            "stale reload dropped after tab switch",
            "A=[stale] dirty=false enc=None B=[B] prompt=false active=1 pending=false",
        )?;
        assert_eq!(project.reads(), 1);
        Ok(())
    }

    #[test]
    fn pending_encoding_reload_drops_result_after_user_edit() -> Result<(), String> {
        let project = std::sync::Arc::new(SnapshotProject::new());
        let (mut app, _guard) = start_async_reload_harness(project.clone());
        let a = ASYNC_RELOAD_CTX.lock().unwrap().as_ref().unwrap().a.clone();
        project
            .files
            .lock()
            .unwrap()
            .insert(a, encode_bytes("中文\n", FileEncoding::Gbk).unwrap());
        project.gate.enable();

        app.press("Seed And Reload")?;
        app.wait_until(
            "encoding read in flight",
            std::time::Duration::from_secs(5),
            {
                let project = project.clone();
                move |_| project.gate.entered()
            },
        )?;
        app.press("Edit A")?;
        wait_for_summary(
            &mut app,
            "edit applied while pending",
            "A=[EDITED] dirty=true",
        )?;

        project.gate.release();
        wait_for_summary(&mut app, "pending reload finished", "pending=false")?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("A=[EDITED] dirty=true enc=None")
                    && text.contains("prompt=false")),
            "stale reload must not overwrite an edit made while reading: {:?}",
            app.screen().texts()
        );
        assert_eq!(project.reads(), 1);
        Ok(())
    }

    #[test]
    fn cancelling_pending_encoding_reload_discards_snapshot() -> Result<(), String> {
        let project = std::sync::Arc::new(SnapshotProject::new());
        let (mut app, _guard) = start_async_reload_harness(project.clone());
        let a = ASYNC_RELOAD_CTX.lock().unwrap().as_ref().unwrap().a.clone();
        project
            .files
            .lock()
            .unwrap()
            .insert(a, encode_bytes("中文\n", FileEncoding::Gbk).unwrap());
        project.gate.enable();

        app.press("Seed And Reload")?;
        app.wait_until(
            "encoding read in flight",
            std::time::Duration::from_secs(5),
            {
                let project = project.clone();
                move |_| project.gate.entered()
            },
        )?;
        app.press("Cancel Reload")?;
        wait_for_summary(&mut app, "reload cancelled", "pending=false")?;
        project.gate.release();
        app.wait(std::time::Duration::from_millis(50))?;
        assert!(
            app.screen()
                .texts()
                .iter()
                .any(|text| text.contains("A=[stale] dirty=false enc=None")
                    && text.contains("pending=false")),
            "cancelled reload must not commit: {:?}",
            app.screen().texts()
        );
        Ok(())
    }
}

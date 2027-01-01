//! Encoding metadata for text revisions. Legacy text rows use kind 0 and
//! UTF-8; new encoded revisions store the encoding in the kind value so raw
//! bytes decode and restore without guessing.
use open_deveco_core::{CoreError, CoreResult, FileEncoding, history::Kind};

const KIND_TEXT: i64 = 0;
const KIND_BINARY: i64 = 1;
const KIND_DIRECTORY: i64 = 2;
const ENCODED_BASE: i64 = 3;

fn encoding_index(encoding: FileEncoding) -> usize {
    FileEncoding::ALL
        .iter()
        .position(|candidate| *candidate == encoding)
        .unwrap_or(0)
}

pub(crate) fn kind_code(kind: Kind, encoding: Option<FileEncoding>) -> i64 {
    match kind {
        Kind::Text => encoding.map_or(KIND_TEXT, |encoding| {
            ENCODED_BASE + encoding_index(encoding) as i64
        }),
        Kind::Binary => KIND_BINARY,
        Kind::Directory => KIND_DIRECTORY,
    }
}

pub(crate) fn parse_kind(code: i64) -> (Kind, Option<FileEncoding>) {
    match code {
        KIND_TEXT => (Kind::Text, None),
        KIND_BINARY => (Kind::Binary, None),
        KIND_DIRECTORY => (Kind::Directory, None),
        ENCODED_BASE..=9 => (
            Kind::Text,
            Some(FileEncoding::ALL[(code - ENCODED_BASE) as usize]),
        ),
        _ => (Kind::Binary, None),
    }
}

fn decodes_cleanly(bytes: &[u8], encoding: &'static encoding_rs::Encoding) -> bool {
    let (text, _, had_errors) = encoding.decode(bytes);
    !had_errors
        && text
            .chars()
            .all(|ch| ch == '\t' || ch == '\n' || ch == '\r' || !ch.is_control())
}

/// Detect the text encoding of document bytes. `hint` is the encoding the
/// editor used to decode the original document; it resolves legacy encodings
/// that cannot be distinguished from raw bytes alone (such as ISO-8859-1).
pub(crate) fn detect_encoding(bytes: &[u8], hint: Option<FileEncoding>) -> Option<FileEncoding> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Some(FileEncoding::Utf8Bom);
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return Some(FileEncoding::Utf16Le);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return Some(FileEncoding::Utf16Be);
    }
    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return Some(FileEncoding::Utf8);
    }
    if let Some(hint) = hint
        && !matches!(hint, FileEncoding::Utf8 | FileEncoding::Utf8Bom)
    {
        return Some(hint);
    }
    if bytes.contains(&0) {
        return None;
    }
    if decodes_cleanly(bytes, encoding_rs::GBK) {
        return Some(FileEncoding::Gbk);
    }
    if decodes_cleanly(bytes, encoding_rs::GB18030) {
        return Some(FileEncoding::Gb18030);
    }
    None
}

/// Encoding for an explicit document snapshot. Unlike automatic scanning,
/// saving a text document always yields an encoding so legacy bytes remain
/// recoverable, or reports unsupported binary bytes before writing.
pub(crate) fn document_encoding(
    bytes: &[u8],
    hint: Option<FileEncoding>,
) -> CoreResult<FileEncoding> {
    if let Some(encoding) = detect_encoding(bytes, hint) {
        return Ok(encoding);
    }
    if let Some(hint) = hint {
        return Ok(hint);
    }
    if bytes.is_empty() {
        return Ok(FileEncoding::Utf8);
    }
    if !bytes.contains(&0) {
        return Ok(FileEncoding::Iso88591);
    }
    Err(CoreError::InvalidInput(
        "Cannot record non-text file bytes in local history before saving".into(),
    ))
}

pub(crate) fn decode_text(bytes: &[u8], encoding: Option<FileEncoding>) -> String {
    match encoding.unwrap_or(FileEncoding::Utf8) {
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
        FileEncoding::Iso88591 => bytes.iter().map(|&byte| byte as char).collect(),
    }
}

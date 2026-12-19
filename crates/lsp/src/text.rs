//! Byte offsets and editor positions shared by local language providers.
use open_deveco_core::{TextPosition, TextRange};
use std::ops::Range;

/// Convert a UTF-8 byte offset into the editor's 0-based line/UTF-16 column pair.
pub(crate) fn position_at(source: &str, offset: usize) -> TextPosition {
    let offset = offset.min(source.len());
    let prefix = &source[..offset];
    let line = prefix.bytes().filter(|&b| b == b'\n').count() as u32;
    let line_start = prefix.rfind('\n').map_or(0, |i| i + 1);
    let column = source[line_start..offset].encode_utf16().count() as u32;
    TextPosition { line, column }
}

pub(crate) fn range_of(source: &str, range: &Range<usize>) -> TextRange {
    TextRange {
        start: position_at(source, range.start),
        end: position_at(source, range.end),
    }
}

pub(crate) fn offset_at(content: &str, pos: TextPosition) -> usize {
    let mut line = 0u32;
    let mut line_start = 0usize;
    for (offset, byte) in content.bytes().enumerate() {
        if line == pos.line {
            break;
        }
        if byte == b'\n' {
            line += 1;
            line_start = offset + 1;
        }
    }
    if line != pos.line {
        return content.len();
    }
    let line_end = content[line_start..]
        .find('\n')
        .map_or(content.len(), |end| line_start + end);
    let mut units = 0usize;
    for (byte, ch) in content[line_start..line_end].char_indices() {
        if units >= pos.column as usize {
            return line_start + byte;
        }
        units += ch.len_utf16();
    }
    line_end
}

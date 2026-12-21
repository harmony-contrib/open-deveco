//! Read the index tables described by OpenHarmony's libpandafile File::Header
//! and resource manager ResHeader / ResIndexHeader. Do not decode instructions,
//! run a disassembler or count the referenced payload a second time.
use super::{CoreResult, MAX_ENTRIES, MIB, Read, read};
use open_deveco_core::{PackageBinary, PackageSection, PackageSectionKind as Part};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, PackageBinary>;
use PackageBinary::{InspectionLimit, UnsupportedOrMalformed as Invalid};

const PREFIX: u64 = 8 * MIB;
const BUDGET: u64 = 64 * MIB;

pub(super) fn inspect(
    file: impl Read,
    size: u64,
    abc: bool,
    inspected: &mut u64,
) -> CoreResult<PackageBinary> {
    let limit = PREFIX.min(size).min(BUDGET.saturating_sub(*inspected));
    if limit == 0 && size != 0 {
        return Ok(InspectionLimit);
    }
    let bytes = if size == limit {
        read(file, size)?
    } else {
        read(file.take(limit), limit)?
    };
    *inspected += bytes.len() as u64;
    if bytes.len() as u64 != limit {
        return Ok(Invalid);
    }
    let mut layout = Layout {
        bytes: &bytes,
        size,
        ranges: BTreeMap::new(),
    };
    let result = if abc {
        layout.abc()
    } else {
        layout.resources()
    };
    Ok(result.unwrap_or_else(|status| status))
}

struct Layout<'a> {
    bytes: &'a [u8],
    size: u64,
    ranges: BTreeMap<u64, (u64, Part, Option<u64>)>,
}

impl Layout<'_> {
    fn word(&self, at: u64) -> Result<u64> {
        if at + 4 > self.size {
            return Err(Invalid);
        }
        let start = usize::try_from(at).map_err(|_| InspectionLimit)?;
        let raw = self.bytes.get(start..start + 4).ok_or(InspectionLimit)?;
        Ok(u32::from_le_bytes(raw.try_into().unwrap()).into())
    }
    fn tag(&self, at: u64, tag: &[u8; 4]) -> Result<()> {
        if self.word(at)? == u64::from(u32::from_le_bytes(*tag)) {
            Ok(())
        } else {
            Err(Invalid)
        }
    }
    fn add(&mut self, start: u64, len: u64, kind: Part, count: Option<u64>) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let end = start
            .checked_add(len)
            .filter(|end| *end <= self.size)
            .ok_or(Invalid)?;
        // Index regions can refer to the same table. Count identical spans
        // once; reject conflicting lengths or partially overlapping ranges.
        if let Some(prev) = self.ranges.insert(start, (end, kind, count))
            && prev != (end, kind, count)
        {
            return Err(Invalid);
        }
        Ok(())
    }
    fn finish(&self, version: String, remainder: Part) -> Result<PackageBinary> {
        let mut last = 0;
        let mut other = self.size;
        let mut totals = BTreeMap::new();
        for (&start, &(end, kind, count)) in &self.ranges {
            if start < last {
                return Err(Invalid);
            }
            let size = end - start;
            last = end;
            other -= size;
            let section = totals.entry(kind).or_insert(PackageSection {
                kind,
                bytes: 0,
                records: None,
            });
            section.bytes += size;
            if let Some(count) = count {
                *section.records.get_or_insert(0) += count;
            }
        }
        let mut sections = totals.into_values().collect::<Vec<_>>();
        if other > 0 {
            sections.push(PackageSection {
                kind: remainder,
                bytes: other,
                records: None,
            });
        }
        Ok(PackageBinary::Layout { version, sections })
    }
    fn index(&mut self, pair: u64, kind: Part, width: u64) -> Result<()> {
        let count = self.word(pair)?;
        let offset = self.word(pair + 4)?;
        if count == u64::from(u32::MAX) && offset == count {
            return Ok(());
        }
        self.add(offset, count * width, kind, Some(count))
    }
    fn abc(&mut self) -> Result<PackageBinary> {
        const HEADER: u64 = 60;
        const REGION: u64 = 40;
        if self.size < HEADER {
            return Err(Invalid);
        }
        if self.bytes.len() < HEADER as usize {
            return Err(InspectionLimit);
        }
        if !self.bytes.starts_with(b"PANDA\0\0\0") || self.word(16)? != self.size {
            return Err(Invalid);
        }
        self.add(0, HEADER, Part::Header, None)?;
        self.add(self.word(20)?, self.word(24)?, Part::Foreign, None)?;
        self.index(28, Part::ClassIndex, 4)?;
        self.index(36, Part::LineNumberIndex, 4)?;
        self.index(44, Part::LiteralIndex, 4)?;
        let regions = self.word(52)?;
        let offset = self.word(56)?;
        if regions > MAX_ENTRIES as u64 {
            return Err(InspectionLimit);
        }
        self.index(52, Part::RegionHeaders, REGION)?;
        for i in 0..regions {
            let pos = offset + i * REGION;
            if self.word(pos)? > self.word(pos + 4)? || self.word(pos + 4)? > self.size {
                return Err(Invalid);
            }
            for table in [8, 16, 24, 32] {
                self.index(pos + table, Part::SymbolIndexes, 4)?;
            }
        }
        let version = self.bytes[12..16]
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(".");
        self.finish(version, Part::BytecodeAndData)
    }
    fn resources(&mut self) -> Result<PackageBinary> {
        if self.word(128)? != self.size || !self.bytes.starts_with(b"Restool") {
            return Err(Invalid);
        }
        let version = self.bytes[..128].split(|c| *c == 0).next().unwrap();
        if !version.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
            return Err(Invalid);
        }
        let version = std::str::from_utf8(version)
            .map_err(|_| Invalid)?
            .to_owned();
        let v2 = version.starts_with("RestoolV2");
        let header = if v2 { 140 } else { 136 };
        self.add(0, header, Part::Header, None)?;
        let mut cursor = header;
        let keys = self.word(132)?;
        if keys > MAX_ENTRIES as u64 {
            return Err(InspectionLimit);
        }
        for _ in 0..keys {
            self.tag(cursor, b"KEYS")?;
            if !v2 {
                let off = self.word(cursor + 4)?;
                self.tag(off, b"IDSS")?;
                let count = self.word(off + 4)?;
                self.add(off, 8 + count * 8, Part::ResourceIds, Some(count))?;
            }
            cursor += 12 + self.word(cursor + 8)? * 8;
            if cursor > self.size {
                return Err(Invalid);
            }
        }
        self.add(header, cursor - header, Part::Qualifiers, Some(keys))?;
        if v2 {
            let data = self.word(136)?;
            self.tag(cursor, b"IDSS")?;
            let ids = self.word(cursor + 4)?;
            let count = self.word(cursor + 12)?;
            if ids < 16 || cursor + ids != data {
                return Err(Invalid);
            }
            self.add(cursor, ids, Part::ResourceIds, Some(count))?;
            self.tag(data, b"DATA")?;
            let len = self.word(data + 4)?;
            if len < 12 || self.word(data + 8)? != count {
                return Err(Invalid);
            }
            self.add(data, len, Part::ResourceOffsets, Some(count))?;
        }
        self.finish(version, Part::ResourceValues)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(file: &mut [u8], at: usize, value: u32) {
        file[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    fn decode(file: &[u8], abc: bool) -> PackageBinary {
        inspect(file, file.len() as u64, abc, &mut 0).unwrap()
    }
    fn check(file: &[u8], abc: bool) -> Vec<PackageSection> {
        let PackageBinary::Layout { sections, .. } = decode(file, abc) else {
            panic!("expected a binary layout")
        };
        assert_eq!(
            sections.iter().map(|s| s.bytes).sum::<u64>(),
            file.len() as u64
        );
        sections
    }
    fn abc() -> Vec<u8> {
        let mut file = vec![0; 192];
        file[..8].copy_from_slice(b"PANDA\0\0\0");
        for (at, n) in [
            (12, 24),
            (16, 192),
            (20, 116),
            (24, 8),
            (28, 2),
            (32, 60),
            (36, 2),
            (40, 184),
            (44, u32::MAX),
            (48, u32::MAX),
            (52, 1),
            (56, 68),
            (68, 124),
            (72, 192),
            (76, 2),
            (80, 108),
            (84, 2),
            (88, 108),
            (92, u32::MAX),
            (96, u32::MAX),
        ] {
            word(&mut file, at, n);
        }
        file
    }

    #[test]
    fn abc_sections_account_for_all_bytes_once_and_validate_offsets() {
        let mut data = abc();
        let parts = check(&data, true);
        for (kind, bytes) in [
            (Part::Header, 60),
            (Part::ClassIndex, 8),
            (Part::SymbolIndexes, 8),
            (Part::RegionHeaders, 40),
            (Part::Foreign, 8),
            (Part::BytecodeAndData, 60),
        ] {
            assert_eq!(parts.iter().find(|s| s.kind == kind).unwrap().bytes, bytes);
        }
        word(&mut data, 88, 112);
        assert_eq!(decode(&data, true), Invalid);
        word(&mut data, 88, u32::MAX);
        assert_eq!(decode(&data, true), Invalid);
        assert_eq!(decode(&data[..28], true), Invalid);
    }

    #[test]
    fn both_restool_layouts_split_qualifiers_ids_and_values() {
        for v2 in [false, true] {
            let mut file = vec![0; 240];
            file[..9].copy_from_slice(if v2 { b"RestoolV2" } else { b"RestoolV1" });
            word(&mut file, 128, 240);
            word(&mut file, 132, 1);
            let header = if v2 { 140 } else { 136 };
            file[header..header + 4].copy_from_slice(b"KEYS");
            word(&mut file, header + 8, 1);
            let ids = header + 20;
            file[ids..ids + 4].copy_from_slice(b"IDSS");
            if v2 {
                word(&mut file, 136, 200);
                word(&mut file, ids + 4, 40);
                word(&mut file, ids + 8, 1);
                word(&mut file, ids + 12, 1);
                file[200..204].copy_from_slice(b"DATA");
                word(&mut file, 204, 32);
                word(&mut file, 208, 1);
            } else {
                word(&mut file, header + 4, ids as u32);
                word(&mut file, ids + 4, 1);
            }
            let sections = check(&file, false);
            assert_eq!(
                sections
                    .iter()
                    .find(|p| p.kind == Part::ResourceIds)
                    .unwrap()
                    .records,
                Some(1)
            );
            assert_eq!(
                sections
                    .iter()
                    .find(|p| p.kind == Part::ResourceValues)
                    .unwrap()
                    .bytes,
                if v2 { 8 } else { 68 }
            );
            word(&mut file, header + 8, u32::MAX);
            assert_eq!(decode(&file, false), Invalid);
        }
    }
    #[test]
    fn truncated_excessive_and_unsupported_headers_have_distinct_limits() {
        let file = abc();
        assert_eq!(
            inspect(&file[..], 192, true, &mut (BUDGET - 16)).unwrap(),
            InspectionLimit
        );
        assert_eq!(inspect(&file[..30], 192, true, &mut 0).unwrap(), Invalid);
        assert_eq!(decode(b"not a binary", false), Invalid);
    }
}

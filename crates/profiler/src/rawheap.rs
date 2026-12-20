//! Dynamic ArkVM rawheap v1 (tagged slots) and v2 (compressed references).
//! See OpenHarmony arkcompiler_ets_runtime/ecmascript/dfx/hprof/rawheap_dump.cpp
//! and rawheap_translate. The metadata at EOF describes the producing VM.
mod metadata;
#[cfg(test)]
mod tests;

use self::metadata::Metadata;
use super::heap::Graph;
use open_deveco_core::{CoreError, CoreResult, ProfileReport, ProfileSampleKind};
use std::{collections::HashMap, fs::File, io::Read, path::Path};

// OOM dumps routinely exceed the text profile limit. Bound the decoded
// graph independently, especially when v2 compresses empty slots to a byte.
const MAX_FILE: usize = 1024 * 1024 * 1024;
const MAX_OBJECTS: usize = 4_000_000;
const MAX_EDGES: usize = 24_000_000;
const MAX_STRINGS: usize = 128 * 1024 * 1024;

fn invalid(message: &str) -> CoreError {
    CoreError::InvalidInput(format!("ArkVM rawheap: {message}"))
}

pub(super) fn import(path: &Path) -> CoreResult<ProfileReport> {
    let io = |e: std::io::Error| invalid(&e.to_string());
    let file = File::open(path).map_err(io)?;
    let size = file.metadata().map_err(io)?.len();
    if size > MAX_FILE as u64 {
        return Err(invalid("maximum file size is 1 GiB"));
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size as usize)
        .map_err(|_| invalid("insufficient memory for file"))?;
    file.take(size).read_to_end(&mut bytes).map_err(io)?;
    let graph = decode(&bytes)?;
    drop(bytes);
    let heap = graph.report()?;
    Ok(ProfileReport {
        kind: Some(ProfileSampleKind::Heap),
        memory_mb: heap.shallow_bytes as f64 / 1048576.,
        heap: Some(heap),
        ..Default::default()
    })
}

fn region(data: &[u8], offset: usize, size: usize) -> CoreResult<&[u8]> {
    data.get(offset..)
        .and_then(|b| b.get(..size))
        .ok_or_else(|| invalid("truncated or out-of-range record"))
}

fn word(data: &[u8], offset: usize) -> CoreResult<usize> {
    let bytes = region(data, offset, 4)?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}

fn address(data: &[u8]) -> u64 {
    if data.len() == 4 {
        u32::from_le_bytes(data.try_into().unwrap()) as u64
    } else {
        u64::from_le_bytes(data.try_into().unwrap())
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> CoreResult<&'a [u8]> {
        let (part, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| invalid("truncated stream"))?;
        self.0 = rest;
        Ok(part)
    }

    fn records(&mut self, n: usize, width: usize) -> CoreResult<std::slice::ChunksExact<'a, u8>> {
        let len = n
            .checked_mul(width)
            .ok_or_else(|| invalid("record length overflow"))?;
        Ok(self.take(len)?.chunks_exact(width))
    }

    fn u32(&mut self) -> CoreResult<usize> {
        word(self.take(4)?, 0)
    }

    fn token(&mut self) -> CoreResult<Option<u64>> {
        // The writer emits 0x02 for all non-pointers, including weak slots.
        // For references the tag byte is itself part of the 32-bit address.
        let tag = self.0.first().ok_or_else(|| invalid("missing reference"))?;
        if tag & 2 != 0 {
            self.take(1)?;
            Ok(None)
        } else if tag & 4 != 0 {
            self.take(5)?;
            Ok(None)
        } else {
            Ok(Some(address(self.take(4)?)))
        }
    }
}

struct Sections<'a> {
    width: usize,
    roots: &'a [u8],
    groups: &'a [u8],
    strings: &'a [u8],
    objects: Vec<&'a [u8]>,
    metadata: Metadata,
}

impl<'a> Sections<'a> {
    fn parse(data: &'a [u8]) -> CoreResult<Self> {
        let version = region(data, 0, 8)?;
        let width = match version.split(|&b| b == 0).next().unwrap_or_default() {
            b"1.0.0" => 8,
            b"" if version == [0; 8] => 8,
            b"2.0.0" => 4,
            _ => return Err(invalid("unsupported format (expected dynamic v1 or v2)")),
        };
        // The footer points to JSON. Immediately before JSON are the index
        // word count and word size. Count is in u32s, not (offset,size) pairs.
        let footer = data.len() - 8;
        let meta = word(data, footer)?;
        let len = word(data, footer + 4)?;
        if meta < 8 || meta > footer || len != footer - meta {
            return Err(invalid("invalid metadata footer"));
        }
        let words = word(data, meta - 8)?;
        if !(6..=8192).contains(&words)
            || !words.is_multiple_of(2)
            || (width == 4 && words != 6)
            || word(data, meta - 4)? != 4
        {
            return Err(invalid("invalid section index"));
        }
        let index = (meta - 8)
            .checked_sub(words * 4)
            .ok_or_else(|| invalid("truncated section index"))?;
        let mut parts = Vec::new();
        let mut end = 8;
        let mut groups = &data[..0];
        for entry in data[index..meta - 8].as_chunks::<8>().0 {
            let offset = word(entry, 0)?;
            let size = word(entry, 4)?;
            if offset < end || size < 8 {
                return Err(invalid("overlapping or undersized section"));
            }
            let part = region(&data[..index], offset, size)?;
            if parts.len() == 1 {
                groups = &data[end..offset];
            }
            parts.push(part);
            end = offset + size;
        }
        Ok(Self {
            width,
            roots: parts.remove(0),
            groups,
            strings: parts.remove(0),
            objects: parts,
            metadata: Metadata::parse(&data[meta..footer])?,
        })
    }

    fn roots(&self, index: &HashMap<u64, usize>, graph: &mut Graph) -> CoreResult<()> {
        let mut seen = vec![false; index.len()];
        let mut root = |value: &[u8]| {
            if let Some(&i) = index.get(&address(value))
                && !std::mem::replace(&mut seen[i], true)
            {
                graph.edge(0, i + 1);
            }
        };
        let mut roots = Reader(self.roots);
        let count = roots.u32()?;
        if roots.u32()? != self.width || count > MAX_OBJECTS {
            return Err(invalid("invalid root table"));
        }
        for bytes in roots.records(count, self.width)? {
            root(bytes);
        }
        if !roots.0.is_empty() {
            return Err(invalid("excess root data"));
        }

        // Newer runtimes append local/global handles, VM and frame roots
        // between the indexed root table and the string section.
        let mut groups = Reader(self.groups);
        for _ in 0..4 {
            if groups.0.is_empty() {
                break;
            }
            let count = groups.u32()?;
            for bytes in groups.records(count, self.width)? {
                root(bytes);
            }
        }
        if !groups.0.is_empty() {
            let count = groups.u32()?;
            if count != u32::MAX as usize {
                for entry in groups.records(count, 8 + self.width)? {
                    root(&entry[8..]);
                }
            }
        }
        if !groups.0.is_empty() || !seen.contains(&true) {
            return Err(invalid("invalid or unresolved GC roots"));
        }
        Ok(())
    }

    fn labels(
        &self,
        index: &HashMap<u64, usize>,
        graph: &mut Graph,
    ) -> CoreResult<Vec<Option<usize>>> {
        if self.strings.len() > MAX_STRINGS {
            return Err(invalid("string section exceeds 128 MiB"));
        }
        let mut labels = vec![None; index.len()];
        let mut strings = Reader(self.strings);
        let count = strings.u32()?;
        if strings.u32()? != 0 || count > MAX_OBJECTS {
            return Err(invalid("invalid string table"));
        }
        for _ in 0..count {
            let len = strings.u32()?;
            let aliases = strings.u32()?;
            let addresses = strings.records(aliases, self.width)?;
            let text = strings.take(len)?;
            if strings.take(1)? != [0] {
                return Err(invalid("unterminated string"));
            }
            let mut label = None;
            for bytes in addresses {
                if let Some(&i) = index.get(&address(bytes)) {
                    labels[i] = Some(
                        *label.get_or_insert_with(|| graph.class(&String::from_utf8_lossy(text))),
                    );
                }
            }
        }
        // Early runtimes did not initialize the final alignment bytes.
        if strings.0.len() > 7 {
            return Err(invalid("excess string data"));
        }
        Ok(labels)
    }
}

// Object indices are zero-based in the table and shifted by one in Graph
// to leave ordinal zero for the synthetic GC root.
struct Object<'a> {
    id: u32,
    native_size: u32,
    size: usize,
    kind: usize,
    body: &'a [u8],
}

#[derive(Default)]
struct Objects<'a> {
    index: HashMap<u64, usize>,
    objects: Vec<Object<'a>>,
    tokens: &'a [u8],
}

impl<'a> Objects<'a> {
    fn read(&mut self, section: &'a [u8], width: usize) -> CoreResult<()> {
        let mut reader = Reader(section);
        let count = reader.u32()?;
        let stride = reader.u32()?;
        if stride < 24 || count > MAX_OBJECTS - self.objects.len() {
            return Err(invalid(
                "invalid object table or more than 4 million objects",
            ));
        }
        let mut rows = reader.records(count, stride)?.peekable();
        let payload = &section[8..];
        if width == 4 {
            self.tokens = reader.0;
        }
        self.index
            .try_reserve(count)
            .map_err(|_| invalid("object index too large"))?;
        self.objects
            .try_reserve_exact(count)
            .map_err(|_| invalid("object table too large"))?;
        while let Some(row) = rows.next() {
            let addr = address(&row[..width]);
            if self.index.insert(addr, self.objects.len()).is_some() {
                return Err(invalid("duplicate object address"));
            }
            // The high half of the ID is an ArkInternalHash, not object identity.
            let id = word(row, 8)? as u32;
            let object = if width == 8 {
                // Relative to the first table row, NOT the first object.
                // Strings physically store only the HClass pointer.
                let offset = word(row, 20)?;
                let end = match rows.peek() {
                    Some(next) => word(next, 20)?,
                    None => payload.len(),
                };
                let body = payload
                    .get(offset..end)
                    .filter(|b| offset >= count * stride && b.len() >= 8)
                    .ok_or_else(|| invalid("invalid object offset"))?;
                Object {
                    id,
                    native_size: 0,
                    size: word(row, 16)?,
                    kind: 0,
                    body,
                }
            } else {
                // nativeSize at +16 is separate from self_size in Ark snapshots.
                Object {
                    id,
                    native_size: word(row, 16)? as u32,
                    size: word(row, 4)?,
                    kind: word(row, 20)?,
                    body: &[],
                }
            };
            self.objects.push(object);
        }
        Ok(())
    }

    fn graph(&self, parts: &Sections<'_>) -> CoreResult<Graph> {
        let mut graph = Graph::new(self.objects.len() + 1)?;
        let root = graph.class("SyntheticRoot");
        graph.object(root, 1, 0, 0)?;
        parts.roots(&self.index, &mut graph)?;
        let labels = parts.labels(&self.index, &mut graph)?;
        let mut tokens = Reader(self.tokens);
        let mut default_labels = [None; 256];
        let mut remaining = MAX_EDGES - self.objects.len();
        for (i, object) in self.objects.iter().enumerate() {
            let body = (parts.width == 8).then_some(object.body);
            let hclass = match body {
                Some(bytes) => address(&bytes[..8]),
                None => address(tokens.take(4)?),
            };
            let &class_index = self
                .index
                .get(&hclass)
                .ok_or_else(|| invalid("unresolved HClass"))?;
            let ty = if body.is_some() {
                let offset = parts
                    .metadata
                    .hclass_bits
                    .ok_or_else(|| invalid("missing HCLASS.BitField"))?;
                word(self.objects[class_index].body, offset)? & 0xff
            } else {
                object.kind
            };
            let kind = parts.metadata.kind(ty)?;
            let label = labels[i].unwrap_or_else(|| {
                *default_labels[ty].get_or_insert_with(|| graph.class(&kind.name))
            });
            let native_size = match (body, kind.binding_size) {
                (Some(bytes), Some(offset)) => word(bytes, offset)? as u64,
                _ => u64::from(object.native_size),
            };
            graph.object(label, u64::from(object.id), object.size as u64, native_size)?;
            let mut link = |to: usize| -> CoreResult<()> {
                if i != to {
                    remaining = remaining
                        .checked_sub(1)
                        .ok_or_else(|| invalid("more than 24 million references"))?;
                    graph.edge(i + 1, to + 1);
                }
                Ok(())
            };
            link(class_index)?;
            if kind.string {
                if body.is_some_and(|b| b.len() != 8) {
                    return Err(invalid("unexpected string payload"));
                }
                continue;
            }
            if object.size < 8
                || !object.size.is_multiple_of(8)
                || body.is_some_and(|b| b.len() != object.size)
            {
                return Err(invalid("invalid object size"));
            }
            let slots = kind.slots(object.size, body)?;
            for offset in (8..object.size).step_by(8) {
                // Even padding and primitive fields occupy a token in v2.
                let reference = match body {
                    Some(bytes) => {
                        let raw = address(&bytes[offset..offset + 8]);
                        // High tag, non-object bits and weak bit respectively.
                        (raw != 0 && raw & 0xffff_0000_0000_0007 == 0).then_some(raw)
                    }
                    None => tokens.token()?,
                };
                if let Some(addr) = reference
                    && (slots.contains(&offset) || kind.field(offset))
                    && let Some(&target) = self.index.get(&addr)
                {
                    link(target)?;
                }
            }
        }
        if !tokens.0.is_empty() {
            return Err(invalid("excess compressed references"));
        }
        Ok(graph)
    }
}

fn decode(data: &[u8]) -> CoreResult<Graph> {
    let parts = Sections::parse(data)?;
    let mut objects = Objects::default();
    for section in &parts.objects {
        objects.read(section, parts.width)?;
    }
    objects.graph(&parts)
}

//! ArkVM metadata uses declaration order for JSType and parent-relative
//! field offsets. Both vary by runtime version, including the string range.
use super::invalid;
use open_deveco_core::CoreResult;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::{collections::HashMap, fmt};

#[derive(Deserialize)]
struct Schema {
    #[serde(deserialize_with = "type_order")]
    type_enum: Vec<String>,
    type_list: Vec<Layout>,
    type_layout: Layouts,
}

// The numeric values are node categories. Parsing through a sorted JSON
// object would change the JSType ordinals and desynchronize the v2 stream.
fn type_order<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    struct Order;
    impl<'de> Visitor<'de> for Order {
        type Value = Vec<String>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an ordered ArkVM type enumeration")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut names = Vec::new();
            while let Some((name, _)) = map.next_entry::<String, u32>()? {
                if names.len() >= 256 || names.contains(&name) {
                    return Err(serde::de::Error::custom("invalid JSType enumeration"));
                }
                names.push(name);
            }
            Ok(names)
        }
    }
    d.deserialize_map(Order)
}

#[derive(Deserialize)]
struct Layouts {
    #[serde(rename = "Type_range")]
    range: Range,
}

#[derive(Deserialize)]
struct Range {
    string_first: String,
    string_last: String,
    #[serde(default)]
    js_object_first: String,
    #[serde(default)]
    js_object_last: String,
}

#[derive(Deserialize)]
struct Layout {
    name: String,
    #[serde(default)]
    node_name: String,
    #[serde(default)]
    visit_type: String,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    offsets: Vec<Field>,
    #[serde(default)]
    end_offset: u32,
}

#[derive(Deserialize)]
struct Field {
    name: String,
    offset: u32,
    size: u32,
}

pub(super) struct Metadata {
    pub hclass_bits: Option<usize>,
    kinds: Vec<Kind>,
}

#[derive(Default)]
pub(super) struct Kind {
    pub name: String,
    pub string: bool,
    pub binding_size: Option<usize>,
    fields: Vec<usize>,
    // Fixed-size layouts end here. Objects may also hold inline references.
    inline: Option<usize>,
    array: Option<(usize, usize)>,
}

impl Kind {
    /// Return the contiguous tagged slot range and the fixed pointer slots
    /// outside it. Only v1 preserves the array's actual length.
    pub fn slots(&self, size: usize, body: Option<&[u8]>) -> CoreResult<std::ops::Range<usize>> {
        if let Some((length, data)) = self.array {
            let capacity = size.saturating_sub(data) / 8;
            let count = match body {
                Some(bytes) => super::word(bytes, length)?.min(capacity),
                None => capacity,
            };
            return Ok(data..data + count * 8);
        }
        Ok(self.inline.unwrap_or(size)..size)
    }

    pub fn field(&self, offset: usize) -> bool {
        self.fields.binary_search(&offset).is_ok()
    }
}

impl Metadata {
    pub fn parse(raw: &[u8]) -> CoreResult<Self> {
        if raw.len() > 4 * 1024 * 1024 {
            return Err(invalid("metadata exceeds 4 MiB"));
        }
        let end = raw.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
        let schema: Schema = serde_json::from_slice(&raw[..end])
            .map_err(|e| invalid(&format!("invalid metadata: {e}")))?;
        let names = &schema.type_enum;
        let range = &schema.type_layout.range;
        let ordinal = |s: &str| names.iter().position(|n| n == s);
        let first = ordinal(&range.string_first).ok_or_else(|| invalid("string type range"))?;
        let last = ordinal(&range.string_last).ok_or_else(|| invalid("string type range"))?;
        if first > last || schema.type_list.len() > 1024 {
            return Err(invalid("invalid type layout"));
        }
        let objects = ordinal(&range.js_object_first).zip(ordinal(&range.js_object_last));
        let mut layouts = HashMap::new();
        for l in &schema.type_list {
            if layouts.insert(l.name.as_str(), l).is_some() {
                return Err(invalid("duplicate type layout"));
            }
        }
        let mut result = Self {
            hclass_bits: None,
            kinds: Vec::new(),
        };
        for (i, name) in names.iter().enumerate() {
            let mut chain = Vec::new();
            let mut parent = layouts.get(name.as_str()).copied();
            while let Some(l) = parent {
                if chain.len() >= 64 || l.offsets.len() > 1024 {
                    return Err(invalid("cyclic or excessive type layout"));
                }
                chain.push(l);
                parent = l
                    .parents
                    .first()
                    .and_then(|p| layouts.get(p.as_str()))
                    .copied();
            }

            let mut kind = Kind {
                name: chain
                    .first()
                    .map(|l| l.node_name.as_str())
                    .filter(|s| !s.is_empty())
                    .map_or_else(|| name.to_ascii_lowercase(), str::to_owned),
                string: (first..=last).contains(&i),
                ..Kind::default()
            };
            let mut base = 0usize;
            let (mut length, mut data) = (None, None);
            let mut array = false;
            for l in chain.into_iter().rev() {
                array |= l.visit_type == "Array";
                for f in &l.offsets {
                    let offset = checked_offset(base, f.offset)?;
                    match (f.name.as_str(), f.size) {
                        ("BitField", 4) if name == "HCLASS" => result.hclass_bits = Some(offset),
                        ("Length", 4) => length = Some(offset),
                        ("Data", 8) if array => data = Some(offset),
                        ("BindingSize", 4) if name == "JS_NATIVE_POINTER" => {
                            kind.binding_size = Some(offset)
                        }
                        (_, 8) if offset >= 8 && offset.is_multiple_of(8) => {
                            kind.fields.push(offset)
                        }
                        _ => {}
                    }
                }
                base = checked_offset(base, l.end_offset)?;
            }
            if array {
                kind.array = Some(
                    length
                        .zip(data)
                        .filter(|&(l, d)| l >= 8 && l + 4 <= d && d.is_multiple_of(8))
                        .ok_or_else(|| invalid("invalid array layout"))?,
                );
            } else if name == "GLOBAL_ENV" {
                kind.inline = Some(8);
            } else if objects.is_some_and(|(a, b)| (a..=b).contains(&i)) {
                kind.inline = Some(base.max(8));
            }
            kind.fields.sort_unstable();
            result.kinds.push(kind);
        }
        Ok(result)
    }

    pub fn kind(&self, index: usize) -> CoreResult<&Kind> {
        self.kinds
            .get(index)
            .ok_or_else(|| invalid("unknown JSType"))
    }
}

fn checked_offset(base: usize, offset: u32) -> CoreResult<usize> {
    base.checked_add(offset as usize)
        .filter(|&v| v <= super::MAX_FILE)
        .ok_or_else(|| invalid("type offset overflow"))
}

//! Small, independently constructed ArkVM snapshots. No device, SDK or
//! checked-in memory images are needed to reproduce the edge cases.
use super::*;
use crate::ArkProfilerService;
use open_deveco_core::ProfilerService;

const SCHEMA: &str = r#"{
  "version":"1.0.0",
  "type_enum":{"INVALID":8,"LINE_STRING":2,"JS_OBJECT":3,"TAGGED_ARRAY":1,"HCLASS":8},
  "type_list":[
    {"name":"TAGGED_OBJECT","end_offset":8},
    {"name":"HCLASS","parents":["TAGGED_OBJECT"],"end_offset":8,
     "offsets":[{"name":"BitField","offset":0,"size":4}]},
    {"name":"TAGGED_ARRAY","parents":["TAGGED_OBJECT"],"visit_type":"Array",
     "offsets":[{"name":"Length","offset":0,"size":4},{"name":"Data","offset":8,"size":8}]},
    {"name":"JS_OBJECT","parents":["TAGGED_OBJECT"],"end_offset":8,
     "offsets":[{"name":"Properties","offset":0,"size":8}]}
  ],
  "type_layout":{"Type_range":{"string_first":"LINE_STRING","string_last":"LINE_STRING",
    "js_object_first":"JS_OBJECT","js_object_last":"JS_OBJECT"}}
}"#;

fn pair(buf: &mut Vec<u8>, left: usize, right: usize) {
    buf.extend((left as u32).to_le_bytes());
    buf.extend((right as u32).to_le_bytes());
}

fn push(buf: &mut Vec<u8>, addr: u64, width: usize) {
    buf.extend(&addr.to_le_bytes()[..width]);
}

fn fixture(v2: bool, string_size: usize) -> Vec<u8> {
    let width = if v2 { 4 } else { 8 };
    // Legacy zero header and the extended header exercise both root offsets.
    let mut buf = if v2 { vec![0; 72] } else { vec![0; 8] };
    if v2 {
        buf[..5].copy_from_slice(b"2.0.0");
        buf[64..71].copy_from_slice(b"dynamic");
    }
    let mut sections = Vec::new();
    let start = buf.len();
    pair(&mut buf, 6, width);
    for addr in [8, 16, 48, 56, 64, 72] {
        push(&mut buf, addr, width);
    }
    pair(&mut sections, start, buf.len() - start);
    if v2 {
        // Local handle duplicates a root; global reference tracking is off.
        for n in [1, 8, 0, 0, 0, u32::MAX] {
            buf.extend(n.to_le_bytes());
        }
    }
    let start = buf.len();
    pair(&mut buf, 3, 0);
    for (name, addrs) in [
        ("Cache", &[8u64][..]),
        ("Cell", &[16, 24][..]),
        ("值", &[32][..]),
    ] {
        pair(&mut buf, name.len(), addrs.len());
        for &addr in addrs {
            push(&mut buf, addr, width);
        }
        buf.extend(name.as_bytes());
        buf.push(0);
    }
    buf.resize(buf.len().next_multiple_of(8), 0);
    pair(&mut sections, start, buf.len() - start);

    // Cache -> Array -> Cell(3) + string(4), Cell(2) -> Cell(3),
    // Cell(2) -weak-> string(4). HClasses are independently rooted.
    let objects: &[(usize, &[u64])] = &[
        (2, &[48, 40, 0]),
        (2, &[48, 24, 33]),
        (2, &[48, 0, 0]),
        (1, &[56]),
        (3, &[64, 2, 24, 32]),
        (4, &[72, 2]),
        (4, &[72, 1]),
        (4, &[72, 3]),
        (4, &[72, 4]),
    ];
    let mut ordinal = 0;
    for batch in objects.chunks(if v2 { objects.len() } else { 5 }) {
        let start = buf.len();
        pair(&mut buf, batch.len(), 24);
        let mut memory = Vec::new();
        for &(ty, words) in batch {
            ordinal += 1;
            let size = if ty == 1 {
                string_size
            } else {
                8 * words.len()
            };
            let id = 101 + ordinal * 2;
            push(&mut buf, ordinal * 8, width);
            if v2 {
                push(&mut buf, size as u64, 4);
                push(&mut buf, id, 8);
                pair(&mut buf, 0, ty);
            } else {
                push(&mut buf, id, 8);
                pair(&mut buf, size, batch.len() * 24 + memory.len());
            }
            for &word in words {
                if v2 && (word == 0 || !word.is_multiple_of(8)) {
                    memory.push(2);
                } else {
                    push(&mut memory, word, width);
                }
            }
        }
        buf.extend(memory);
        pair(&mut sections, start, buf.len() - start);
    }
    buf.extend(&sections);
    pair(&mut buf, sections.len() / 4, 4);
    let meta = buf.len();
    buf.extend(SCHEMA.as_bytes());
    buf.push(0);
    pair(&mut buf, meta, SCHEMA.len() + 1);
    buf
}

#[test]
fn legacy_and_compressed_snapshots_have_identical_strong_paths() {
    let legacy = decode(&fixture(false, 203)).unwrap().report().unwrap();
    let compressed = decode(&fixture(true, 203)).unwrap().report().unwrap();
    assert_eq!(legacy, compressed);
    assert_eq!(legacy.objects, 10);
    assert_eq!(legacy.dominators[4].object_id, 109);
    assert_eq!(legacy.dominators[4].distance, Some(3));
    assert_eq!(legacy.dominators[3].dominator, Some(0));
    assert_eq!(legacy.retainers(3), [3, 2, 0]);
    assert!(legacy.dominators[0].children.contains(&3));
    assert_eq!(legacy.retainers(4), [4, 5, 1, 0]);
    assert_eq!(legacy.dominators[1].retained_bytes, 24 + 32 + 203);
    assert_eq!(legacy.dominators[4].class_name.as_ref(), "值");
    assert_eq!(
        legacy
            .classes
            .iter()
            .find(|c| c.name == "Cell")
            .unwrap()
            .count,
        2
    );
}

#[test]
fn import_and_compare_across_versions_keeps_after_paths() {
    let service = ArkProfilerService::new();
    let temp = tempfile::tempdir().unwrap();
    let load = |v2, size| {
        let path = temp.path().join("capture.RAWHEAP");
        std::fs::write(&path, fixture(v2, size)).unwrap();
        let report = service.import_profile(&path).unwrap();
        assert_eq!(report.kind, Some(ProfileSampleKind::Heap));
        report.heap.unwrap()
    };
    let before = load(false, 16);
    let after = load(true, 80);
    let delta = service.compare_heap(&before, &after).unwrap();
    assert!(delta.compared);
    let cache = delta.classes.iter().find(|c| c.name == "Cache").unwrap();
    assert_eq!(
        (cache.count_delta, cache.shallow_delta, cache.retained_delta),
        (0, 0, 64)
    );
    assert_eq!(delta.retainers(4), [4, 5, 1, 0]);
}

#[test]
fn rejects_truncation_bad_references_and_unbounded_counts() {
    for v2 in [false, true] {
        let valid = fixture(v2, 12);
        for end in 0..valid.len() {
            assert!(decode(&valid[..end]).is_err(), "accepted prefix {end}");
        }
        let meta = word(&valid, valid.len() - 8).unwrap();
        let index = meta - 8 - 4 * word(&valid, meta - 8).unwrap();
        let roots = word(&valid, index).unwrap();
        let strings = word(&valid, index + 8).unwrap();
        let objects = word(&valid, index + 16).unwrap();
        let count = word(&valid, objects).unwrap();
        let memory = objects + 8 + count * 24;
        for at in [
            0,
            roots,
            strings + 8,
            objects,
            objects + 4,
            objects + 8 + 20,
            memory,
            index,
            meta - 8,
            valid.len() - 4,
        ] {
            let mut bad = valid.clone();
            bad[at..at + 4].fill(0xff);
            assert!(decode(&bad).is_err(), "accepted corrupt item {at}");
        }
        let mut cyclic = valid[..meta].to_vec();
        let schema = SCHEMA.replace(
            r#""name":"TAGGED_OBJECT""#,
            r#""name":"TAGGED_OBJECT","parents":["TAGGED_OBJECT"]"#,
        );
        cyclic.extend(schema.as_bytes());
        pair(&mut cyclic, meta, schema.len());
        assert!(decode(&cyclic).is_err());
    }
}

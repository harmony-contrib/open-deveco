use open_deveco_core::{HiLogEntry, HiLogLevel, hilog::HiLogRecord};

fn word<'a>(tail: &mut &'a str) -> Option<&'a str> {
    let rest = tail.trim_start();
    if rest.is_empty() {
        return None;
    }
    let (word, after) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    *tail = after;
    Some(word)
}

fn level(s: &str) -> Option<HiLogLevel> {
    if s.len() != 1 {
        return None;
    }
    HiLogLevel::parse_char(s.chars().next()?)
}

fn structured(raw: &str) -> Option<HiLogRecord> {
    let mut rest = raw;
    let date = word(&mut rest)?;
    let time = word(&mut rest)?;
    if !date.contains('-') || !time.contains(':') {
        return None;
    }
    let ids = word(&mut rest)?;
    let (pid, tid) = match ids.split_once('-') {
        Some(pair) => pair,
        None => (ids, word(&mut rest)?),
    };
    let (pid, tid) = (pid.parse().ok()?, tid.parse().ok()?);
    let field = word(&mut rest)?;
    // Device output has a leading level and a trailing colon on the tag.
    // IDE/archived rows can use pid-tid and a separate package and level.
    let (meta, package, severity) = if let Some(severity) = level(field) {
        (word(&mut rest)?, None, severity)
    } else {
        let bundle = word(&mut rest)?;
        (field, Some(bundle), level(word(&mut rest)?)?)
    };
    let meta = meta.trim_end_matches(':');
    let (domain, suffix) = meta.split_once('/').unwrap_or(("", meta));
    let (process, tag) = match suffix.split_once('/') {
        Some((name, tag)) => (Some(name), tag),
        None => (None, suffix),
    };
    let inferred = process
        .and_then(|name| name.split(':').next())
        .filter(|name| {
            name.contains('.')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        });
    Some(HiLogRecord {
        process: process.filter(|s| !s.is_empty()).map(str::to_owned),
        bundle: package
            .or(inferred)
            .filter(|s| !s.is_empty() && *s != "-")
            .map(str::to_owned),
        entry: HiLogEntry {
            timestamp: format!("{date} {time}"),
            pid,
            tid,
            level: severity,
            domain: domain.into(),
            tag: tag.into(),
            message: rest.trim_start().into(),
            raw: raw.into(),
        },
    })
}

pub(super) fn parse(raw: &str) -> Option<HiLogRecord> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    Some(structured(raw).unwrap_or_else(|| {
        HiLogEntry {
            timestamp: String::new(),
            pid: 0,
            tid: 0,
            level: HiLogLevel::Info,
            domain: String::new(),
            tag: "hilog".into(),
            message: raw.into(),
            raw: raw.into(),
        }
        .into()
    }))
}

#[test]
fn parses_device_and_ide_fields_without_losing_the_message_or_process_name() {
    let device =
        parse("12-24 12:34:56.999 67 68 I A03200/com.app:widget/Tag: 文件: error").unwrap();
    assert_eq!(device.bundle.as_deref(), Some("com.app"));
    assert_eq!(device.process.as_deref(), Some("com.app:widget"));
    assert_eq!(device.entry.tag, "Tag");
    assert_eq!(device.entry.message, "文件: error");
    let ide = parse("01-01 00:00:00.001 12345-12346 Domain1/ProcessName1/Tag1 com.example D hello")
        .unwrap();
    assert_eq!(ide.process.as_deref(), Some("ProcessName1"));
    assert_eq!(ide.bundle.as_deref(), Some("com.example"));
    assert_eq!((ide.entry.pid, ide.entry.tid), (12345, 12346));
    assert_eq!(ide.entry.domain, "Domain1");
    assert_eq!(ide.entry.level, HiLogLevel::Debug);
    assert_eq!(ide.entry.message, "hello");
    assert_eq!(parse(" at test (Index.ets:1:3)").unwrap().entry.pid, 0);
    assert!(parse("   ").is_none());
}

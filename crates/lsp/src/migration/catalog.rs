//! On-demand declaration indexes. Cache only the imported SDK files.
use regex::Regex;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::SystemTime,
};

#[derive(Default, Clone, Debug)]
pub(super) struct Api {
    pub since: u32,
    pub deprecated: Option<u32>,
    pub replace: Option<String>,
    pub cap: Option<String>,
    pub permissions: Vec<String>,
    pub atomic: bool,
    pub cross: bool,
}
static SINCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)@since\s+(\d+)").unwrap());
static DEPRECATED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)@deprecated(?:\s+(?:since\s+)?(\d+))?").unwrap());
static REPLACE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:@useinstead\s+|use\s+)([@\w.:#]+)(?:\(|\s+instead|\s|$)").unwrap()
});
static CAP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@syscap\s+(SystemCapability\.[\w.]+)").unwrap());
static PERMISSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"ohos\.permission\.[A-Za-z0-9_.]+").unwrap());
static DOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)/\*\*(.*?)\*/\s*([^/\n;{]+)").unwrap());
static DECL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z_$][\w$]*)\s*(?:\??\s*(?:<[^>()]*>)?\s*\(|\??\s*:|$)").unwrap()
});
static REEXPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)(?:import|export)\s+([^;'\x22]+?)\s+from\s+['\x22](@[\w.-]+)['\x22]"#)
        .unwrap()
});
fn number(s: &str) -> Option<u32> {
    s.parse().ok()
}
impl Api {
    pub fn parse(doc: &str) -> Self {
        let deprecated = DEPRECATED.captures(doc);
        let mut permissions = Vec::new();
        for line in doc.lines().filter(|l| l.contains("@permission")) {
            permissions.extend(
                PERMISSION
                    .find_iter(line)
                    .map(|m| m.as_str().trim_end_matches('.').to_owned()),
            );
        }
        Self {
            since: SINCE
                .captures_iter(doc)
                .filter_map(|c| number(&c[1]))
                .min()
                .unwrap_or(0),
            deprecated: deprecated.map(|c| c.get(1).and_then(|v| number(v.as_str())).unwrap_or(0)),
            replace: doc
                .lines()
                .filter(|l| l.to_ascii_lowercase().contains("instead"))
                .find_map(|line| {
                    REPLACE
                        .captures(line)
                        .map(|c| c[1].trim_end_matches('.').to_owned())
                }),
            cap: CAP
                .captures(doc)
                .map(|c| c[1].trim_end_matches('.').to_owned()),
            permissions,
            atomic: doc.contains("@atomicservice"),
            cross: doc.contains("@crossplatform"),
        }
    }
}

#[derive(Default)]
struct Library {
    symbols: HashMap<String, Api>,
    exports: HashMap<String, (String, String)>,
}
fn parse(text: &str) -> Library {
    let mut lib = Library::default();
    for doc in DOC.captures_iter(text) {
        let Some(name) = DECL.captures(doc[2].trim()) else {
            continue;
        };
        let api = Api::parse(&doc[1]);
        // The oldest overload determines when a call name became available.
        let slot = lib
            .symbols
            .entry(name[1].to_owned())
            .or_insert_with(|| api.clone());
        if api.since < slot.since {
            *slot = api;
        }
    }
    for decl in REEXPORT.captures_iter(text) {
        for spec in decl[1].split(',') {
            let words = spec
                .trim_matches(|c: char| c.is_whitespace() || matches!(c, '{' | '}'))
                .split_whitespace()
                .filter(|s| *s != "type")
                .collect::<Vec<_>>();
            if let (Some(symbol), Some(local)) = (words.first(), words.last()) {
                lib.exports
                    .insert(local.to_string(), (decl[2].to_string(), symbol.to_string()));
            }
        }
    }
    lib
}

struct Revision {
    time: SystemTime,
    size: u64,
    lib: Arc<Library>,
}
#[derive(Default)]
pub(crate) struct Catalog(Mutex<HashMap<PathBuf, Revision>>);
impl Catalog {
    fn read(&self, file: &Path) -> Option<Arc<Library>> {
        let meta = file.metadata().ok()?;
        let time = meta.modified().ok()?;
        if let Some(hit) = self.0.lock().ok()?.get(file)
            && hit.time == time
            && hit.size == meta.len()
        {
            return Some(hit.lib.clone());
        }
        let lib = Arc::new(parse(&fs::read_to_string(file).ok()?));
        let mut cache = self.0.lock().ok()?;
        if cache.len() >= 256 {
            cache.clear()
        }
        cache.insert(
            file.into(),
            Revision {
                time,
                size: meta.len(),
                lib: lib.clone(),
            },
        );
        Some(lib)
    }
    fn module(&self, dirs: &[PathBuf], name: &str) -> Option<Arc<Library>> {
        if !name.starts_with('@') || name.contains(['/', '\\']) {
            return None;
        }
        for dir in dirs {
            for group in ["api", "kits", "arkts"] {
                for suffix in ["d.ets", "d.ts"] {
                    let file = dir.join("ets").join(group).join(format!("{name}.{suffix}"));
                    if let Some(lib) = self.read(&file) {
                        return Some(lib);
                    }
                }
            }
        }
        None
    }
    pub(super) fn resolve(
        &self,
        dirs: &[PathBuf],
        module: &str,
        import: &str,
        member: &str,
    ) -> Option<Api> {
        let mut lib = self.module(dirs, module)?;
        let mut binding = import.to_owned();
        for _ in 0..4 {
            if let Some((next, remote)) = lib.exports.get(&binding) {
                let remote = remote.clone();
                let Some(next) = self.module(dirs, next) else {
                    break;
                };
                lib = next;
                binding = remote;
            } else {
                break;
            }
        }
        let name = if member.is_empty() { &binding } else { member };
        lib.symbols
            .get(name)
            .or_else(|| lib.symbols.get(&binding))
            .cloned()
    }
    pub(super) fn native(&self, header: &Path, name: &str) -> Option<Api> {
        self.read(header)?.symbols.get(name).cloned()
    }
}

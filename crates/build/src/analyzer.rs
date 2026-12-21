//! Inspect packages in memory. Archive paths are labels and are never extracted.
mod binary;
use hapsigner::{ApplicationVerifier, InputFormat, SignError};
use open_deveco_core::{
    CoreError, CoreResult, ModuleSummary, PackageAnalysisReport, PackageEntry, PackageSignature,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    path::Path,
};

const MIB: u64 = 1024 * 1024;
const MAX_PACKAGE: u64 = 512 * MIB;
const MAX_METADATA: u64 = 2 * MIB;
const MAX_ENTRIES: usize = 100_000;

fn invalid(e: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(e.to_string())
}

pub(super) fn read(reader: impl Read, limit: u64) -> CoreResult<Vec<u8>> {
    let mut buf = vec![];
    reader
        .take(limit + 1)
        .read_to_end(&mut buf)
        .map_err(invalid)?;
    if buf.len() as u64 > limit {
        return Err(invalid("Package analysis size limit exceeded"));
    }
    Ok(buf)
}

pub(crate) fn analyze(path: &Path) -> CoreResult<PackageAnalysisReport> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "hap" | "app" | "har" | "hsp" | "hqf") {
        return Err(invalid("Expected a HAP, APP, HSP, HAR or HQF file"));
    }
    let file = fs::File::open(path).map_err(invalid)?;
    if !file.metadata().map_err(invalid)?.is_file() {
        return Err(invalid("Expected a regular package file"));
    }
    let bytes = read(file, MAX_PACKAGE)?;
    let mut inspector = Inspector::default();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let root = if ext == "har" && !bytes.starts_with(b"PK") {
        if bytes.starts_with(&[0x1f, 0x8b]) {
            inspector.tar(flate2::read::GzDecoder::new(bytes.as_slice()), &name)?
        } else {
            inspector.tar(bytes.as_slice(), &name)?
        }
    } else {
        inspector.zip(&bytes, &name, ext == "app")?
    };
    Ok(PackageAnalysisReport {
        archive_bytes: bytes.len() as u64,
        root,
        ..inspector.report
    })
}

pub(super) fn signature(bytes: &[u8]) -> PackageSignature {
    let verified = match ApplicationVerifier::new(bytes).verify(InputFormat::Zip) {
        Ok(v) => v,
        Err(SignError::InvalidZip("HAP has no signing block")) => {
            return PackageSignature::Unsigned;
        }
        Err(e) => return PackageSignature::Invalid(e.to_string()),
    };
    let (Some(version), Some(algorithm)) = (verified.signing_block_version, verified.algorithm)
    else {
        return PackageSignature::Invalid("Missing signing block data".into());
    };
    let mut certificates = vec![];
    for der in verified.certificates {
        match crate::signing::certificate(&der) {
            Ok(cert) => certificates.push(cert),
            Err(e) => return PackageSignature::Invalid(e.to_string()),
        }
    }
    PackageSignature::Verified {
        version,
        algorithm: algorithm.hvigor_name().into(),
        certificates,
    }
}

#[derive(Default)]
struct Inspector {
    report: PackageAnalysisReport,
    count: usize,
    preview_bytes: u64,
    binary_bytes: u64,
    nested_bytes: u64,
}

impl Inspector {
    fn zip(&mut self, bytes: &[u8], name: &str, app: bool) -> CoreResult<PackageEntry> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(invalid)?;
        self.report.signatures.push((name.into(), signature(bytes)));
        let mut root = Tree::default();
        for i in 0..archive.len() {
            let mut file = archive.by_index(i).map_err(invalid)?;
            if file.is_dir() {
                continue;
            }
            let path = file.name().map_err(invalid)?.into_owned();
            let size = file.size();
            let packed = file.compressed_size();
            let lower = path.to_ascii_lowercase();
            if app
                && (lower.ends_with(".hap") || lower.ends_with(".hsp") || lower.ends_with(".hqf"))
            {
                self.nested_bytes = self.nested_bytes.saturating_add(size);
                if self.nested_bytes > MAX_PACKAGE {
                    return Err(invalid("Nested packages exceed 512 MiB"));
                }
                let inner = read(file, size)?;
                let mut module = self.zip(&inner, &path, false)?;
                module.compressed = Some(packed);
                module.size = size;
                root.insert(&path, module)?;
            } else {
                self.leaf(&mut root, &path, size, Some(packed), &mut file)?;
            }
        }
        root.finish(name)
    }

    fn tar(&mut self, reader: impl Read, name: &str) -> CoreResult<PackageEntry> {
        let mut tar = tar::Archive::new(reader.take(2 * MAX_PACKAGE + 1));
        let mut root = Tree::default();
        let mut expanded = 0u64;
        for file in tar.entries().map_err(invalid)? {
            let mut file = file.map_err(invalid)?;
            if !file.header().entry_type().is_file() {
                continue;
            }
            expanded = expanded.saturating_add(file.size());
            if expanded > 2 * MAX_PACKAGE {
                return Err(invalid("Expanded HAR exceeds 1 GiB"));
            }
            let path = file.path().map_err(invalid)?.to_string_lossy().into_owned();
            self.leaf(&mut root, &path, file.size(), None, &mut file)?;
        }
        if self.count == 0 {
            return Err(invalid("Empty HAR archive"));
        }
        root.finish(name)
    }

    fn leaf(
        &mut self,
        root: &mut Tree,
        path: &str,
        size: u64,
        compressed: Option<u64>,
        file: impl Read,
    ) -> CoreResult<()> {
        self.count += 1;
        if self.count > MAX_ENTRIES {
            return Err(invalid("Too many package entries"));
        }
        let lower = path.to_lowercase();
        let base = lower.rsplit('/').next().unwrap_or_default();
        let category = if lower.ends_with(".abc") {
            "ArkTS (.abc)"
        } else if lower.ends_with(".so") {
            "Native (.so)"
        } else if base == "resources.index" {
            "resources.index"
        } else if lower.split('/').any(|s| s == "resources") {
            "Resources"
        } else {
            "Other"
        };
        let total = self.report.categories.entry(category.into()).or_default();
        *total = total
            .checked_add(size)
            .ok_or_else(|| invalid("Package size overflow"))?;
        let metadata = matches!(
            base,
            "module.json" | "module.json5" | "pack.info" | "patch.json"
        );
        let mut preview = None;
        let mut binary = None;
        if base.ends_with(".abc") || base == "resources.index" {
            binary = Some(Box::new(binary::inspect(
                file,
                size,
                base.ends_with(".abc"),
                &mut self.binary_bytes,
            )?));
        } else if metadata && (size > MAX_METADATA || self.preview_bytes + size > 16 * MIB) {
            self.report
                .warnings
                .push(format!("{path}: metadata limit exceeded"));
        } else if metadata
            || (size <= 64 * 1024
                && self.preview_bytes + size < 8 * MIB
                && matches!(
                    lower.rsplit('.').next(),
                    Some(
                        "json"
                            | "json5"
                            | "xml"
                            | "txt"
                            | "ts"
                            | "ets"
                            | "js"
                            | "info"
                            | "md"
                            | "css"
                            | "svg"
                    )
                ))
        {
            let bytes = read(file, size)?;
            self.preview_bytes += bytes.len() as u64;
            if let Ok(text) = String::from_utf8(bytes) {
                if metadata {
                    let doc = if base == "module.json5" {
                        json5::from_str::<Value>(&text).map_err(invalid)
                    } else {
                        serde_json::from_str(&text).map_err(invalid)
                    };
                    match doc {
                        Ok(v) => summary(&v, &mut self.report.modules),
                        Err(e) => self.report.warnings.push(format!("{path}: {e}")),
                    }
                }
                preview = Some(text);
            } else if metadata {
                self.report.warnings.push(format!("{path}: invalid UTF-8"));
            }
        }
        root.insert(
            path,
            PackageEntry {
                size,
                compressed,
                preview,
                binary,
                ..Default::default()
            },
        )
    }
}

#[derive(Default)]
struct Tree {
    dirs: BTreeMap<String, Tree>,
    files: Vec<PackageEntry>,
}
impl Tree {
    fn insert(&mut self, path: &str, mut entry: PackageEntry) -> CoreResult<()> {
        let (dirs, name) = path.rsplit_once('/').unwrap_or(("", path));
        if path.len() > 4096 || dirs.split('/').count() > 64 {
            return Err(invalid("Package path too deep"));
        }
        let mut parent = self;
        for dir in dirs.split('/').filter(|s| !s.is_empty() && *s != ".") {
            parent = parent.dirs.entry(dir.into()).or_default();
        }
        entry.name = name.to_string();
        parent.files.push(entry);
        Ok(())
    }

    fn finish(mut self, name: &str) -> CoreResult<PackageEntry> {
        for (dir, child) in self.dirs {
            self.files.push(child.finish(&dir)?);
        }
        self.files
            .sort_by(|a, b| b.size.cmp(&a.size).then(a.name.cmp(&b.name)));
        let size = self
            .files
            .iter()
            .try_fold(0_u64, |s, e| s.checked_add(e.size))
            .ok_or_else(|| invalid("Package size overflow"))?;
        let compressed = self
            .files
            .iter()
            .try_fold(0_u64, |s, e| s.checked_add(e.compressed?));
        Ok(PackageEntry {
            name: name.into(),
            children: self.files,
            size,
            compressed,
            preview: None,
            binary: None,
        })
    }
}

fn add_names(value: &Value, names: &mut Vec<String>) {
    for item in value.as_array().into_iter().flatten() {
        if let Some(s) = item.as_str().or_else(|| item["name"].as_str())
            && !names.iter().any(|n| n == s)
        {
            names.push(s.into());
        }
    }
}

fn summary(doc: &Value, out: &mut Vec<ModuleSummary>) {
    let (app, modules) = if let Some(list) = doc["summary"]["modules"].as_array() {
        (&doc["summary"]["app"], list.as_slice())
    } else {
        (&doc["app"], std::slice::from_ref(&doc["module"]))
    };
    for m in modules {
        let Some(name) = m["name"]
            .as_str()
            .or_else(|| m["distro"]["moduleName"].as_str())
        else {
            continue;
        };
        let module = if let Some(v) = out.iter_mut().find(|item| item.name == name) {
            v
        } else {
            out.push(ModuleSummary {
                name: name.into(),
                ..Default::default()
            });
            out.last_mut().unwrap()
        };
        if let Some(bundle) = app["bundleName"].as_str() {
            module.bundle = bundle.into();
        }
        module.min_api = m["apiVersion"]["compatible"]
            .as_u64()
            .or(module.min_api)
            .or_else(|| app["minAPIVersion"].as_u64().map(|api| api % 1000));
        module.patch_version = app["patchVersionCode"].as_u64().or(module.patch_version);
        for k in ["deviceTypes", "deviceType"] {
            add_names(&m[k], &mut module.devices);
        }
        for k in ["abilities", "extensionAbilities"] {
            add_names(&m[k], &mut module.abilities);
        }
        for k in ["requestPermissions", "permissions"] {
            add_names(&m[k], &mut module.permissions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for &(name, data) in files {
            zip.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn compressed_hap_and_nested_app_merge_modules_without_double_counting() {
        let dir = tempfile::tempdir().unwrap();
        let manifest=br#"{"app":{"bundleName":"org.demo","minAPIVersion":60100023},"module":{"name":"entry","requestPermissions":[{"name":"ohos.permission.INTERNET"}],"abilities":[{"name":"EntryAbility"}]}}"#;
        let hap = zip_bytes(&[
            ("ets/modules.abc", &[3; 2048]),
            ("libs/arm64-v8a/lib.so", &[8; 512]),
            ("resources/base/media/icon.png", &[0; 1024]),
            ("module.json", manifest),
        ]);
        let pack=br#"{"summary":{"modules":[{"distro":{"moduleName":"entry"},"deviceType":["tablet"],"abilities":[{"name":"EntryAbility"}]}]}}"#;
        for ext in ["hap", "hsp", "app"] {
            let path = dir.path().join(format!("demo.{ext}"));
            let app = ext == "app";
            let bytes = if app {
                zip_bytes(&[("pack.info", pack), ("entry.hap", &hap)])
            } else {
                hap.clone()
            };
            fs::write(&path, &bytes).unwrap();
            let r = analyze(&path).unwrap();
            assert_eq!(r.archive_bytes, bytes.len() as u64);
            assert_eq!(r.categories["ArkTS (.abc)"], 2048);
            assert_eq!(r.categories["Resources"], 1024);
            assert_eq!(r.categories["Native (.so)"], 512);
            assert_eq!(r.modules.len(), 1);
            let m = &r.modules[0];
            assert_eq!(m.min_api, Some(23));
            assert_eq!(m.abilities, ["EntryAbility"]);
            assert_eq!(m.permissions, ["ohos.permission.INTERNET"]);
            assert_eq!(r.signatures[0].1, PackageSignature::Unsigned);
            if app {
                assert_eq!(r.signatures.len(), 2);
                assert_eq!(r.root.size, (pack.len() + hap.len()) as u64);
                assert_eq!(m.devices, ["tablet"]);
                assert_eq!(r.root.children[0].children.len(), 4);
            } else {
                assert_eq!(r.root.children[0].name, "ets");
                assert!(r.root.compressed.unwrap() < r.root.size);
            }
        }
    }

    #[test]
    fn compressed_tar_har_has_no_fabricated_packed_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.har");
        let encoder = flate2::write::GzEncoder::new(
            fs::File::create(&path).unwrap(),
            flate2::Compression::default(),
        );
        let mut tar = tar::Builder::new(encoder);
        let data = b"{module:{name:'library',deviceTypes:['phone']}}";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, "package/src/main/module.json5", &data[..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
        let r = analyze(&path).unwrap();
        assert_eq!(r.root.compressed, None);
        assert_eq!(r.modules[0].devices, ["phone"]);
        assert_eq!(r.root.size, data.len() as u64);
    }

    #[test]
    fn hqf_patch_manifest_and_binary_layouts_survive_nested_analysis() {
        use open_deveco_core::{PackageBinary, PackageSectionKind};
        let dir = tempfile::tempdir().unwrap();
        let mut abc = vec![0; 128];
        abc[..8].copy_from_slice(b"PANDA\0\0\0");
        abc[12] = 24;
        abc[16] = 128;
        let patch=zip_bytes(&[
            ("patch.json",br#"{"app":{"bundleName":"org.example.demo","patchVersionCode":7},"module":{"name":"entry"}}"#),
            ("ets/modules.abc",&abc),
            ("resources.index", b"truncated"),
        ]);
        for nested in [false, true] {
            let file = dir
                .path()
                .join(if nested { "demo.app" } else { "entry.HQF" });
            let bytes = if nested {
                zip_bytes(&[("entry.hqf", &patch)])
            } else {
                patch.clone()
            };
            fs::write(&file, bytes).unwrap();
            let report = analyze(&file).unwrap();
            assert_eq!(report.modules[0].patch_version, Some(7));
            assert_eq!(report.categories["ArkTS (.abc)"], 128);
            assert_eq!(report.categories["resources.index"], 9);
            let root = if nested {
                &report.root.children[0]
            } else {
                &report.root
            };
            let find = |name: &str| root.children.iter().find(|e| e.name == name).unwrap();
            let binary = &find("ets").children[0];
            let Some(PackageBinary::Layout { version, sections }) = binary.binary.as_deref() else {
                panic!("missing ABC")
            };
            assert_eq!(version, "24.0.0.0");
            assert_eq!(sections[0].kind, PackageSectionKind::Header);
            assert_eq!(sections[1].bytes, 68);
            assert_eq!(
                find("resources.index").binary.as_deref(),
                Some(&PackageBinary::UnsupportedOrMalformed)
            );
            assert!(find("patch.json").preview.is_some());
            assert_eq!(report.signatures.len(), if nested { 2 } else { 1 });
        }
    }

    #[test]
    fn malformed_package_and_invalid_manifest_are_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.hap");
        fs::write(&path, "bad").unwrap();
        assert!(analyze(&path).is_err());
        fs::write(&path, zip_bytes(&[("module.json", b"{")])).unwrap();
        let report = analyze(&path).unwrap();
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.root.children[0].preview.as_deref(), Some("{"));
    }
}

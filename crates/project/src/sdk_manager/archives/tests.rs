use super::*;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

fn zip_with(entries: &[(&str, &[u8])], links: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (path, data) in entries {
        zip.start_file(*path, options).unwrap();
        zip.write_all(data).unwrap();
    }
    for (path, target) in links {
        zip.add_symlink(*path, *target, options).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn tar_with(files: &[(&str, &[u8])], links: &[(&str, &str, tar::EntryType)]) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut writer = tar::Builder::new(gzip);
    for &(path, target, kind) in links {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_mode(0o777);
        h.set_size(0);
        writer.append_link(&mut h, path, target).unwrap();
    }
    for &(path, data) in files {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o755);
        h.set_size(data.len() as u64);
        h.set_cksum();
        writer.append_data(&mut h, path, data).unwrap();
    }
    writer.into_inner().unwrap().finish().unwrap()
}

fn local(path: &Path, kind: Kind) -> SdkPackageInfo {
    let bytes = fs::read(path).unwrap();
    SdkPackageInfo {
        component: kind,
        api_version: "API14".into(),
        name: kind.id().into(),
        version: "5.0.2".into(),
        platform: String::new(),
        size_bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
        url: open_deveco_core::path::path_to_file_uri(path),
        installed: false,
        installed_version: None,
        update_available: false,
        installed_path: None,
        disk_size_bytes: 0,
    }
}

#[test]
fn sdk_agent_caps_network_inactivity_without_timing_out_long_transfers() {
    let agent = build_agent(None).unwrap();
    assert_eq!(agent.config().timeouts().global, None);
    assert_eq!(agent.config().timeouts().recv_body, None);
    assert!(agent.config().timeout_per_read().is_some());
    assert!(agent.config().timeouts().connect.is_some());
}

#[test]
fn offline_components_share_one_archive_and_preserve_unselected_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let sdk = dir.path().join("sdk");
    let version = sdk.join("API14");
    fs::create_dir_all(version.join("ets")).unwrap();
    fs::write(version.join("ets/keep"), b"old").unwrap();
    let src = dir.path().join("local package.tar.gz");
    fs::write(
        &src,
        tar_with(
            &[
                ("ohos-sdk/ets.zip", b"not requested"),
                (
                    "ohos-sdk/toolchains.zip",
                    &zip_with(&[("hdc", b"sample")], &[]),
                ),
                (
                    "ohos-sdk/native.zip",
                    &zip_with(&[("native/llvm/bin/clang", b"test")], &[]),
                ),
            ],
            &[],
        ),
    )
    .unwrap();
    let packages = [local(&src, Kind::Native), local(&src, Kind::Toolchains)];
    let mut changed = packages.clone();
    changed[0].sha256 = "0".repeat(64);
    assert!(install_packages(&sdk, &changed[..1], None, None, &|_| {}, &|| false).is_err());
    assert!(src.is_file());
    assert!(!version.join("native").exists());
    install_packages(
        &sdk,
        &packages,
        None,
        Some("invalid proxy ignored offline"),
        &|_| {},
        &|| false,
    )
    .unwrap();
    assert_eq!(fs::read(version.join("ets/keep")).unwrap(), b"old");
    assert_eq!(
        fs::read(version.join("native/llvm/bin/clang")).unwrap(),
        b"test"
    );
    assert_eq!(fs::read(version.join("toolchains/hdc")).unwrap(), b"sample");
    assert!(src.is_file());
    let unknown = local(&src, Kind::Previewer);
    assert!(install_packages(&sdk, &[unknown], None, None, &|_| {}, &|| false).is_err());
    assert!(!version.join("previewer").exists());
}

#[test]
fn mixed_archives_expand_only_component_zips_and_preserve_the_import_source() {
    let dir = tempfile::tempdir().unwrap();
    let sdk = dir.path().join("sdk");
    let src = dir.path().join("SDK.tar.gz");
    fs::write(
        &src,
        tar_with(
            &[
                ("release/ets/templates/native.zip", b"project template"),
                (
                    "release/native.zip",
                    &zip_with(&[("bin/clang", b"compiler")], &[]),
                ),
            ],
            &[],
        ),
    )
    .unwrap();
    let packages = [local(&src, Kind::Native), local(&src, Kind::Ets)];
    install_packages(&sdk, &packages, None, None, &|_| {}, &|| false).unwrap();
    let api = sdk.join("API14");
    assert_eq!(
        fs::read(api.join("ets/templates/native.zip")).unwrap(),
        b"project template"
    );
    assert_eq!(fs::read(api.join("native/bin/clang")).unwrap(), b"compiler");
    let inside = api.join("native/import.zip");
    fs::write(&inside, zip_with(&[("bin/clang", b"other")], &[])).unwrap();
    let pkg = local(&inside, Kind::Native);
    assert!(install_packages(&sdk, &[pkg], None, None, &|_| {}, &|| false).is_err());
    assert!(inside.is_file());
    fs::write(
        &src,
        zip_with(
            &[("ets/script", b"other"), ("native/data", b"new")],
            &[("native/alias", "../ets/script")],
        ),
    )
    .unwrap();
    let pkg = local(&src, Kind::Native);
    assert!(install_packages(&sdk, &[pkg], None, None, &|_| {}, &|| false).is_err());
    assert_eq!(fs::read(api.join("native/bin/clang")).unwrap(), b"compiler");
}

#[test]
fn flat_tar_and_zip_support_forward_references_and_safe_relative_links() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("SDK");
    let archive = dir.path().join("flat.part");
    let bytes = tar_with(
        &[("native/bin/clang", b"compiler")],
        &[
            ("native/bin/cc", "native/bin/clang", tar::EntryType::Link),
            ("native/bin/clang++", "clang", tar::EntryType::Symlink),
            (
                "native/lib/compiler",
                "../bin/clang++",
                tar::EntryType::Symlink,
            ),
        ],
    );
    fs::write(&archive, &bytes).unwrap();
    safe_extract_archive(&archive, &target).unwrap();
    for path in ["native/bin/clang++", "native/bin/cc", "native/lib/compiler"] {
        assert_eq!(fs::read(target.join(path)).unwrap(), b"compiler");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            fs::metadata(target.join("native/bin/cc")).unwrap().ino(),
            fs::metadata(target.join("native/bin/clang")).unwrap().ino()
        );
        assert_eq!(
            fs::read_link(target.join("native/bin/clang++")).unwrap(),
            Path::new("clang")
        );
    }
    fs::write(
        &archive,
        zip_with(
            &[("native/lib/libx.so.1", b"lib")],
            &[("native/lib/libx.so", "libx.so.1")],
        ),
    )
    .unwrap();
    safe_extract_archive(&archive, &target).unwrap();
    assert_eq!(fs::read(target.join("native/lib/libx.so")).unwrap(), b"lib");
    assert!(!target.join("native/bin").exists());
    fs::write(&archive, &bytes[..bytes.len() - 4]).unwrap();
    assert!(safe_extract_archive(&archive, &target).is_err());
    assert!(target.join("native/lib/libx.so").exists());
}

#[test]
fn external_links_cycles_and_symlink_parents_never_replace_a_prior_sdk() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("bad.zip");
    let target = dir.path().join("out");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("keep"), b"v1").unwrap();
    for bytes in [
        zip_with(&[("bin/a", b"x")], &[("bin/b", "../../x")]),
        zip_with(&[("bin/a", b"x")], &[("bin/b", "/etc")]),
        zip_with(&[("bin/a", b"x")], &[("bin/b", "C:/x")]),
        zip_with(&[("bin/a", b"x")], &[("bin/b", "c"), ("bin/c", "b")]),
        zip_with(
            &[("bin/a", b"x"), ("other/f", b"data")],
            &[("bin", "other")],
        ),
        tar_with(
            &[("bin/a", b"x")],
            &[("bin/b", "../escape", tar::EntryType::Link)],
        ),
    ] {
        fs::write(&archive, bytes).unwrap();
        assert!(safe_extract_archive(&archive, &target).is_err());
        assert_eq!(fs::read(target.join("keep")).unwrap(), b"v1");
    }
    assert!(!dir.path().join("escape").exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn cancelling_in_a_member_or_between_replacements_restores_the_whole_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.zip");
    fs::write(
        &path,
        zip_with(&[("ets/data", &vec![0; DOWNLOAD_CHUNK * 6])], &[]),
    )
    .unwrap();
    let polls = AtomicUsize::new(0);
    let result = extract::prepare(&path, &dir.path().join("stage"), &[Kind::Ets], &|| {
        polls.fetch_add(1, Ordering::Relaxed) >= 4
    });
    assert_eq!(result.unwrap_err(), cancelled_err());
    let stage = stage(dir.path()).unwrap();
    let mut trees = Vec::new();
    for name in ["ets", "native"] {
        let source = stage.path().join(name);
        let dest = dir.path().join(name);
        fs::create_dir(&source).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("old"), b"prior").unwrap();
        fs::write(source.join("new"), b"new").unwrap();
        trees.push((source, dest));
    }
    let cancelled = || dir.path().join("ets/new").exists();
    assert_eq!(
        publish::commit(stage, trees, &cancelled).unwrap_err(),
        cancelled_err()
    );
    for name in ["ets", "native"] {
        assert!(dir.path().join(name).join("old").exists());
        assert!(!dir.path().join(name).join("new").exists());
    }
}

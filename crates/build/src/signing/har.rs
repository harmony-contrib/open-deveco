//! HAR is a gzip-compressed tar of a package directory. Its signature covers
//! the directory tree, unlike the signing block on a HAP, HSP or APP.
use super::*;
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use hapsigner::{HarSigner, HarSigningMaterial, HarVerifier};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Component;

fn extract(path: &Path, temp: &Path) -> CoreResult<PathBuf> {
    let mut archive = tar::Archive::new(GzDecoder::new(fs::File::open(path).map_err(io_error)?));
    let mut remaining = 4_u64 * 1024 * 1024 * 1024;
    for (index, item) in archive.entries().map_err(io_error)?.enumerate() {
        let mut item = item.map_err(io_error)?;
        if index >= 100_000 || item.size() > remaining {
            return Err(invalid("HAR package exceeds extraction limits"));
        }
        remaining -= item.size();
        let kind = item.header().entry_type();
        let name = item.path().map_err(io_error)?;
        if !name.starts_with("package")
            || name
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
            || !kind.is_file() && !kind.is_dir()
        {
            return Err(invalid(
                "Expected regular files below the HAR package directory",
            ));
        }
        let target = temp.join(&name);
        if kind.is_dir() {
            fs::create_dir_all(&target).map_err(io_error)?;
        } else {
            fs::create_dir_all(
                target
                    .parent()
                    .ok_or_else(|| invalid("Missing HAR parent"))?,
            )
            .map_err(io_error)?;
            let mut file = fs::File::create_new(&target).map_err(io_error)?;
            if std::io::copy(&mut item, &mut file).map_err(io_error)? != item.size() {
                return Err(invalid("Truncated HAR entry"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = item.header().mode().map_err(io_error)? & 0o755;
                file.set_permissions(fs::Permissions::from_mode(mode | 0o600))
                    .map_err(io_error)?;
            }
        }
    }
    // Consume the gzip footer too, so a truncated stream cannot become signed.
    std::io::copy(
        &mut archive.into_inner().take(remaining + 1),
        &mut std::io::sink(),
    )
    .map_err(io_error)
    .and_then(|size| {
        if size > remaining {
            Err(invalid("Excess data in HAR"))
        } else {
            Ok(())
        }
    })?;
    let package = temp.join("package");
    if !package.join("oh-package.json5").is_file() && !package.join("oh-package.json").is_file() {
        return Err(invalid("Missing HAR package manifest"));
    }
    Ok(package)
}

pub(super) fn pack(package: &Path, file: impl Write) -> CoreResult<()> {
    let mut builder = tar::Builder::new(GzEncoder::new(file, Compression::default()));
    builder.follow_symlinks(false);
    builder
        .append_dir_all("package", package)
        .map_err(io_error)?;
    builder
        .into_inner()
        .map_err(io_error)?
        .finish()
        .map_err(io_error)?;
    Ok(())
}

pub(super) fn verify(path: &Path) -> CoreResult<(SignatureVerification, Value)> {
    let temp = tempfile::tempdir().map_err(io_error)?;
    let package = extract(path, temp.path())?;
    let result = HarVerifier::verify_directory(&package)
        .map_err(|_| invalid("Invalid HAR signature or content"))?;
    let certificate = certificates::certificate(&result.certificates.concat())?;
    let profile = result
        .profile
        .ok_or_else(|| invalid("Missing HAR provisioning profile"))?;
    let doc = certificates::checked_document(profile, &certificate)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path).map_err(io_error)?, &mut hash).map_err(io_error)?;
    Ok((
        SignatureVerification {
            package_sha256: hash.finalize().into(),
            // Directory signatures have no application signing block.
            block_version: 0,
            algorithm: result.algorithm.hvigor_name().into(),
            certificate,
            debug: doc["type"] == "debug",
        },
        doc,
    ))
}

pub(super) fn sign(
    runner: &BuildRunner,
    cfg: SigningConfig,
    path: &Path,
) -> CoreResult<BuildArtifact> {
    let key_alias = cfg
        .key_alias
        .as_deref()
        .ok_or_else(|| invalid("Missing HAR key alias"))?;
    if key_alias.starts_with("agc:") {
        return Err(invalid("HAR signing requires a local identity"));
    }
    let cert = fs::read(
        cfg.certpath
            .ok_or_else(|| invalid("Missing HAR certificate"))?,
    )
    .map_err(io_error)?;
    let expected = certificates::certificate(&cert)?;
    if !expected.valid_now {
        return Err(invalid("Signing certificate is not currently valid"));
    }
    let keystore = fs::read(
        cfg.store_file
            .ok_or_else(|| invalid("Missing HAR storeFile"))?,
    )
    .map_err(io_error)?;
    let profile =
        fs::read(cfg.profile.ok_or_else(|| invalid("Missing HAR profile"))?).map_err(io_error)?;
    let store_password = cfg.store_password.as_deref().unwrap_or_default();
    let algorithm = cfg
        .sign_alg
        .as_deref()
        .unwrap_or("SHA256withECDSA")
        .parse()
        .map_err(|_| invalid("Unsupported HAR signing algorithm"))?;
    let signer = HarSigner::from_keystore(HarSigningMaterial {
        keystore: &keystore,
        store_password,
        key_alias,
        key_password: cfg.key_password.as_deref().unwrap_or(store_password),
        sign_certificate_chain: &cert,
        profile: Some(&profile),
        algorithm,
    })
    .map_err(|_| invalid("Cannot load HAR signing material"))?;
    let staging = tempfile::tempdir().map_err(io_error)?;
    let package = extract(path, staging.path())?;
    signer
        .sign_directory(&package)
        .map_err(|_| invalid("Cannot sign HAR package"))?;
    let output_path = signed_output_path(path);
    let mut temp = tempfile::NamedTempFile::new_in(
        path.parent()
            .ok_or_else(|| invalid("Missing HAR output directory"))?,
    )
    .map_err(io_error)?;
    pack(&package, temp.as_file_mut())?;
    if verify(temp.path())?.0.certificate.sha256 != expected.sha256 {
        return Err(invalid("Unexpected HAR signer"));
    }
    if runner.cancel_flag.load(Ordering::SeqCst) {
        return Err(CoreError::ProcessFailed("HAR signing cancelled".into()));
    }
    temp.persist(&output_path).map_err(|e| io_error(e.error))?;
    Ok(BuildArtifact {
        target: BuildTarget::Har,
        output_path,
        signed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(root: &Path) -> PathBuf {
        let package = root.join("package");
        fs::create_dir(&package).unwrap();
        fs::write(
            package.join("oh-package.json5"),
            r#"{"name":"library","version":"1.0.0"}"#,
        )
        .unwrap();
        fs::write(package.join("index.ets"), "export class Entry {}").unwrap();
        let har = root.join("lib.har");
        pack(&package, fs::File::create(&har).unwrap()).unwrap();
        har
    }

    #[test]
    fn signs_a_staged_har_and_verifies_the_published_contents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let runner = BuildRunner {
            signing_dir: Some(root.join("vault")),
            ..Default::default()
        };
        let config = runner.generate_debug("test", "org.example.dev").unwrap();
        let unsigned = archive(root);
        let bytes = fs::read(&unsigned).unwrap();
        let result = runner
            .sign_artifact(config, &unsigned, BuildTarget::Har)
            .unwrap();
        assert!(result.signed && result.output_path.ends_with("lib-signed.har"));
        assert_eq!(fs::read(unsigned).unwrap(), bytes);
        assert!(runner.verify(&result.output_path).unwrap().debug);
        let staged = tempfile::tempdir().unwrap();
        let dir = extract(&result.output_path, staged.path()).unwrap();
        fs::write(dir.join("index.ets"), "changed").unwrap();
        pack(&dir, fs::File::create(&result.output_path).unwrap()).unwrap();
        assert!(runner.verify(&result.output_path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn hvigor_packages_without_vault_references_and_keeps_project_unchanged() {
        use open_deveco_core::{BuildBackend, BuildRequest, BuildService, BuildTask, HvigorDaemon};
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let runner = BuildRunner {
            signing_dir: Some(root.join("private")),
            ..Default::default()
        };
        let profile = root.join("build-profile.json5");
        fs::write(&profile,r#"{app:{products:[{name:"demo",signingConfig:"test"}]},modules:[{name:"entry",srcPath:"entry"}]}"#).unwrap();
        fs::create_dir(root.join("entry")).unwrap();
        let mut settings = runner.settings(&root).unwrap();
        settings
            .configs
            .push(runner.generate_debug("test", "org.example.dev").unwrap());
        runner.save(&root, &settings).unwrap();
        let saved = fs::read(&profile).unwrap();
        archive(&root);
        let wrapper = root.join("hvigorw");
        fs::write(
            &wrapper,
            r#"#!/bin/sh
set -eu
case "$*" in
  --stop-daemon|--status-daemon) echo "$1" > command; exit 0 ;;
  *assembleHar) ;;
  *) exit 13 ;;
esac
if grep -q signingConfig build-profile.json5;then exit 14;fi
mkdir -p entry/build/demo/outputs/default
cp lib.har entry/build/demo/outputs/default/lib.har
"#,
        )
        .unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let mut req = BuildRequest {
            workspace_root: root.clone(),
            module_name: "entry".into(),
            target_name: "default".into(),
            product_name: "demo".into(),
            module_root: Some(root.join("entry")),
            target: Some(BuildTarget::Har),
            task: BuildTask::Build,
            sign: true,
            ..Default::default()
        };
        req.toolchain.build_backend = BuildBackend::Hvigor;
        for (cmd, flag) in [
            (HvigorDaemon::Status, "--status-daemon"),
            (HvigorDaemon::Stop, "--stop-daemon"),
        ] {
            assert!(runner.hvigor_daemon(&req, cmd).unwrap().success);
            assert_eq!(
                fs::read_to_string(root.join("command")).unwrap().trim(),
                flag
            );
        }
        let report = runner.run_build(&req).unwrap();
        assert!(report.success, "{:?}", report.logs);
        let artifact = report.artifact.unwrap();
        assert_eq!(
            artifact.output_path,
            root.join("entry/build/demo/outputs/default/lib-signed.har")
        );
        assert!(artifact.signed && runner.verify(&artifact.output_path).unwrap().debug);
        assert_eq!(fs::read(profile).unwrap(), saved);
    }
}

//! SDK-backed IDL/Taihe actions. Keep the last successful output on compiler errors.
mod inputs;
pub(crate) mod language;
mod projection;
#[cfg(test)]
mod regression;

use inputs::{module_file, within};
use open_deveco_core::{
    CoreError, CoreResult, Diagnostic, DiagnosticSeverity, LanguageBuildReport,
    LanguageBuildRequest, LanguageId, ToolchainSettings,
};
use open_deveco_interop::idl::Dialect;
use open_deveco_toolchain as tools;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::Ordering,
};

fn compiler(settings: &ToolchainSettings, idl: bool) -> CoreResult<PathBuf> {
    let tool = if idl { "idl" } else { "taihe/bin/taihec" };
    let root = settings
        .sdk_path
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("OHOS_SDK_ROOT").map(PathBuf::from))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| CoreError::InvalidInput("Configure an absolute SDK path".into()))?;
    ["default/openharmony", "openharmony", ""]
        .into_iter()
        .map(|prefix| {
            root.join(prefix)
                .join("toolchains")
                .join(format!("{tool}{}", std::env::consts::EXE_SUFFIX))
        })
        .find(|p| p.is_file())
        .ok_or_else(|| {
            tools::failure(format!(
                "Missing SDK toolchains/{tool} under {}",
                root.display()
            ))
        })
}

fn diagnostic(dir: &Path, line: &str) -> Option<Diagnostic> {
    if let Some((before, message)) = line.split_once("] error:") {
        return tools::diagnostic(
            dir,
            before.rsplit_once('[')?.1,
            DiagnosticSeverity::Error,
            message,
        );
    }
    tools::located_message(dir, line)
}

fn supports_ani(bin: &Path, job: &LanguageBuildRequest<'_>) -> CoreResult<bool> {
    let mut advertised = false;
    let mut probe = LanguageBuildRequest {
        root: job.root,
        toolchain: job.toolchain,
        cancel: job.cancel,
        output: &mut |_| {},
    };
    if !tools::stream(Command::new(bin).arg("--help"), &mut probe, |line| {
        advertised |= line
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .any(|word| word == "ani-bridge");
    })? {
        return Err(tools::failure("Unable to query taihec backends"));
    }
    Ok(advertised)
}

pub(super) fn generate(
    file: &Path,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    let dialect = LanguageId::builtin(file)
        .and_then(language::dialect)
        .ok_or_else(|| CoreError::InvalidInput("Expected .idl or .taihe".into()))?;
    let root = job.root;
    if !file.is_absolute() || !file.is_file() || !within(root, file) {
        return Err(CoreError::InvalidInput(
            "Expected a local interface file in the build directory".into(),
        ));
    }
    let idl = dialect == Dialect::Idl;
    let bin = compiler(job.toolchain, idl)?;
    let sources = inputs::collect(file, dialect, job)?;
    let relative = file.strip_prefix(root).unwrap();
    let folder = root
        .join("build/generated")
        .join(relative.parent().unwrap());
    let output = folder.join(file.file_name().unwrap());
    let marker = ".open-deveco-generated";
    if !within(root, &output)
        || output.exists() && (!output.join(marker).is_file() || output.join(marker).is_symlink())
    {
        return Err(CoreError::InvalidInput(format!(
            "Refusing to replace {}",
            output.display()
        )));
    }
    fs::create_dir_all(&folder).map_err(tools::failure)?;
    let stage = tempfile::tempdir_in(&folder).map_err(tools::failure)?;
    let next = stage.path().join("output");
    fs::create_dir(&next).map_err(tools::failure)?;
    let mut commands = vec![];
    let mut original = std::collections::BTreeMap::new();
    if idl {
        for (mode, subdir) in [("--gen-ts", "arkts"), ("--gen-cpp", "cpp")] {
            let mut cmd = Command::new(&bin);
            cmd.arg("-c")
                .arg(file)
                .arg(mode)
                .arg("-d")
                .arg(next.join(subdir));
            commands.push(cmd);
        }
    } else {
        let mut cmd = Command::new(&bin);
        cmd.arg("-O").arg(next.join("cpp"));
        for backend in [
            "abi-header",
            "abi-source",
            "cpp-common",
            "cpp-author",
            "cpp-user",
        ] {
            cmd.args(["-G", backend]);
        }
        if supports_ani(&bin, job)? {
            cmd.args(["-G", "ani-bridge"]);
        } else {
            (job.output)("[taihec] ani-bridge unavailable in this SDK. Generating C++ and ArkTS declarations.".into());
        }
        original = inputs::taihe_inputs(root, &sources, &stage.path().join("sources"))?;
        cmd.args(original.keys());
        commands.push(cmd);
    }
    let mut report = LanguageBuildReport::default();
    for cmd in &mut commands {
        let success = tools::stream(cmd, job, |line| {
            if let Some(mut d) = diagnostic(root, line) {
                if let Some(path) = original.get(&d.file) {
                    d.file = path.clone();
                }
                report.diagnostics.push(d);
            }
        })?;
        if !success
            || report
                .diagnostics
                .iter()
                .any(|d| d.severity == DiagnosticSeverity::Error)
        {
            return Ok(report);
        }
    }
    if !idl {
        let dest = next.join("arkts");
        for (source, text) in &sources {
            let declaration = dest
                .join(source.strip_prefix(root).unwrap())
                .with_extension("d.ts");
            fs::create_dir_all(declaration.parent().unwrap()).map_err(tools::failure)?;
            fs::write(declaration, projection::declarations(root, source, text)?)
                .map_err(tools::failure)?;
        }
    }
    let artifacts = tools::discover(&next, true, |_| true);
    if !["arkts", "cpp"]
        .iter()
        .all(|part| artifacts.iter().any(|p| p.starts_with(next.join(part))))
    {
        return Err(tools::failure("SDK did not generate both interfaces"));
    }
    for (path, text) in sources {
        if job.cancel.load(Ordering::Acquire)
            || !within(root, &path)
            || fs::read_to_string(path).map_err(tools::failure)? != text
        {
            return Err(tools::failure("Generation cancelled or input changed"));
        }
    }
    fs::write(next.join(marker), b"").map_err(tools::failure)?;
    let previous = folder.join(format!(
        ".previous-{}",
        file.file_name().unwrap().to_string_lossy()
    ));
    let replace = output.exists();
    if replace {
        if previous.exists() || previous.is_symlink() {
            return Err(tools::failure(format!(
                "Unresolved backup: {}",
                previous.display()
            )));
        }
        fs::rename(&output, &previous).map_err(tools::failure)?;
    }
    if let Err(e) = fs::rename(&next, &output) {
        if replace {
            fs::rename(&previous, &output).map_err(tools::failure)?;
        }
        return Err(tools::failure(e));
    }
    if replace {
        fs::remove_dir_all(previous).map_err(tools::failure)?;
    }
    report.artifacts = artifacts
        .iter()
        .map(|p| output.join(p.strip_prefix(&next).unwrap()))
        .collect();
    report.success = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_taihe_signatures_and_maps_sdk_errors() {
        let taihe_declarations = |text: &str| {
            projection::declarations(Path::new("."), Path::new("./example.taihe"), text)
        };
        assert_eq!(
            taihe_declarations("// a\nfunction plus(x: i32, y: i32): i32;\nfunction reset();")
                .unwrap(),
            "export function plus(x: number, y: number): number;\nexport function reset(): void;\n"
        );
        assert!(taihe_declarations("function bad(x: NativePtr);").is_err());
        let root = Path::new("src");
        for msg in [
            "[IDL-GEN]: [Parse:3] [IBroken.idl:4:23] error:bad input",
            "broken.taihe:4:23: error: missing type",
        ] {
            let d = diagnostic(root, msg).unwrap();
            assert_eq!((d.line, d.column), (4, 23));
            assert!(d.file.starts_with(root));
        }
    }
    #[test]
    #[ignore = "requires an OpenHarmony SDK with idl and taihec"]
    fn sdk_interfaces() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let settings = ToolchainSettings {
            sdk_path: Some(std::env::var("OHOS_SDK_ROOT").unwrap()),
            ..Default::default()
        };
        let mut job = LanguageBuildRequest {
            root,
            toolchain: &settings,
            cancel: &false.into(),
            output: &mut |line| println!("{line}"),
        };
        for (name, text, bad) in [
            (
                "ICompass.idl",
                "interface OHOS.Example.ICompass {\n int Heading([in] int offset);\n}",
                "interface OHOS.Example.ICompass {\n int Heading(\n}",
            ),
            (
                "compass.taihe",
                "function heading(offset: i32): i32;",
                "function heading(offset: Invalid): i32;",
            ),
        ] {
            let src = root.join(name);
            fs::write(&src, text).unwrap();
            for _ in 0..2 {
                let report = generate(&src, &mut job).unwrap();
                assert!(report.success && report.artifacts.iter().all(|p| p.is_file()));
                assert!(
                    report
                        .artifacts
                        .iter()
                        .any(|p| p.extension().is_some_and(|s| s == "ts"))
                );
            }
            fs::write(&src, bad).unwrap();
            let report = generate(&src, &mut job).unwrap();
            assert!(!report.success && report.diagnostics.iter().any(|d| d.file == src));
            assert!(
                root.join("build/generated")
                    .join(name)
                    .join("arkts")
                    .is_dir()
            );
        }
        let nested = root.join("entry/idl");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            nested.join("types.taihe"),
            "struct Position { x: i32; y: i32; }",
        )
        .unwrap();
        let api = nested.join("tracker.taihe");
        fs::write(
            &api,
            "from types use Position;\ninterface Tracker { locate(): Position; }",
        )
        .unwrap();
        let report = generate(&api, &mut job).unwrap();
        assert!(report.success, "{:?}", report.diagnostics);
        let declarations = root.join("build/generated/entry/idl/tracker.taihe/arkts/entry/idl");
        assert!(declarations.join("types.d.ts").is_file());
        assert!(
            fs::read_to_string(declarations.join("tracker.d.ts"))
                .unwrap()
                .contains("locate(): Position;")
        );
        // Nested storage uses the package name, not the basename, for taihec.
        let model = nested.join("model/types.taihe");
        fs::create_dir(nested.join("model")).unwrap();
        fs::rename(nested.join("types.taihe"), &model).unwrap();
        fs::write(
            &api,
            "from model.types use Position;\ninterface Tracker { locate(): Position; }",
        )
        .unwrap();
        let report = generate(&api, &mut job).unwrap();
        assert!(report.success, "{:?}", report.diagnostics);
        fs::write(&model, "struct Position { x: Invalid; }").unwrap();
        let report = generate(&api, &mut job).unwrap();
        assert!(!report.success && report.diagnostics.iter().any(|d| d.file == model));
    }
}

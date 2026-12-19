//! SDK-backed IDL/Taihe actions. Keep the last successful output on compiler errors.
use open_deveco_core::{
    CoreError, CoreResult, Diagnostic, DiagnosticSeverity, LanguageBuildReport,
    LanguageBuildRequest, ToolchainSettings,
};
use open_deveco_toolchain as tools;
use regex::Regex;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{LazyLock, atomic::Ordering},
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

fn ark_type(raw: &str) -> Option<String> {
    let t = raw.trim();
    for (container, name) in [
        ("Array", "Array"),
        ("Optional", "Optional"),
        ("Vector", "Array"),
    ] {
        if let Some(inner) = t
            .strip_prefix(container)
            .and_then(|s| s.strip_prefix('<'))
            .and_then(|s| s.strip_suffix('>'))
        {
            let value = ark_type(inner)?;
            return Some(if name == "Optional" {
                format!("{value} | undefined")
            } else {
                format!("Array<{value}>")
            });
        }
    }
    Some(
        match t {
            "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64" | "f32" | "f64" => "number",
            "bool" => "boolean",
            "String" | "string" => "string",
            "void" | "" => "void",
            _ => return None,
        }
        .to_string(),
    )
}

// SDKs exposing only ABI/C++ generators have no ArkTS emitter. Project the
// supported free functions and report unsupported declarations explicitly.
fn taihe_declarations(src: &str) -> CoreResult<String> {
    static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?s)^\s*function\s+([A-Za-z_]\w*)\s*\(([^()]*)\)\s*(?::\s*([^;]*))?\s*;")
            .unwrap()
    });
    let code = open_deveco_interop::mask(src, true);
    let mut remaining = code.trim();
    let mut output = String::new();
    let unsupported = || {
        CoreError::InvalidInput(
            "Taihe ArkTS projection requires free functions with supported types".into(),
        )
    };
    while !remaining.is_empty() {
        let caps = SIGNATURE.captures(remaining).ok_or_else(unsupported)?;
        let mut params = vec![];
        for param in caps[2].split(',').filter(|p| !p.trim().is_empty()) {
            let (name, ty) = param.split_once(':').ok_or_else(unsupported)?;
            params.push(format!(
                "{}: {}",
                name.trim(),
                ark_type(ty).ok_or_else(unsupported)?
            ));
        }
        let result = ark_type(caps.get(3).map_or("", |r| r.as_str())).ok_or_else(unsupported)?;
        output.push_str(&format!(
            "export function {}({}): {result};\n",
            &caps[1],
            params.join(", ")
        ));
        remaining = remaining[caps[0].len()..].trim_start();
    }
    if output.is_empty() {
        return Err(unsupported());
    }
    Ok(output)
}

pub(super) fn generate(
    file: &Path,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    let idl = match file.extension().and_then(|s| s.to_str()) {
        Some("idl") => true,
        Some("taihe") => false,
        _ => return Err(CoreError::InvalidInput("Expected .idl or .taihe".into())),
    };
    let root = job.root;
    if file.parent() != Some(root) || !file.is_absolute() || !file.is_file() || file.is_symlink() {
        return Err(CoreError::InvalidInput(
            "Expected a local interface file in the build directory".into(),
        ));
    }
    let bin = compiler(job.toolchain, idl)?;
    let source = fs::read_to_string(file).map_err(tools::failure)?;
    let folder = root.join("build/generated");
    let output = folder.join(file.file_name().unwrap());
    let marker = ".open-deveco-generated";
    if root.join("build").is_symlink()
        || folder.is_symlink()
        || output.is_symlink()
        || output.exists() && !output.join(marker).is_file()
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
        cmd.arg(file);
        commands.push(cmd);
    }
    let mut report = LanguageBuildReport::default();
    for cmd in &mut commands {
        let success = tools::stream(cmd, job, |line| {
            if let Some(d) = diagnostic(root, line) {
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
        fs::create_dir(&dest).map_err(tools::failure)?;
        fs::write(
            dest.join(file.with_extension("d.ts").file_name().unwrap()),
            taihe_declarations(&source)?,
        )
        .map_err(tools::failure)?;
    }
    let artifacts = tools::discover(&next, true, |_| true);
    if !["arkts", "cpp"]
        .iter()
        .all(|part| artifacts.iter().any(|p| p.starts_with(next.join(part))))
    {
        return Err(tools::failure("SDK did not generate both interfaces"));
    }
    if job.cancel.load(Ordering::Acquire)
        || fs::read_to_string(file).map_err(tools::failure)? != source
    {
        return Err(tools::failure("Generation cancelled or input changed"));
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
    }
}

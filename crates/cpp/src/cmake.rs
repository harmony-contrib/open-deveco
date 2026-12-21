//! Match each module's externalNativeOptions to the selected CMake manifest.
use super::*;
use serde_json::Value;
use std::fs;

pub(super) const OUT: &str = "build/ohos-cpp";
const ABIS: [&str; 3] = ["arm64-v8a", "armeabi-v7a", "x86_64"];

#[derive(Default)]
struct Options {
    abis: Vec<String>,
    args: Vec<String>,
    cpp: Option<String>,
    c: Option<String>,
    targets: Vec<String>,
}
fn invalid(s: impl std::fmt::Display) -> CoreError {
    CoreError::InvalidInput(format!("externalNativeOptions: {s}"))
}
fn strings(v: &Value) -> CoreResult<Vec<String>> {
    match v {
        Value::Null => Ok(vec![]),
        Value::String(s) => Ok(vec![s.clone()]),
        Value::Array(a) => a
            .iter()
            .map(|x| {
                x.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("expected a string"))
            })
            .collect(),
        _ => Err(invalid("expected a string or array of strings")),
    }
}
// Hvigor stores target options in buildOption and build mode overrides
// directly on each buildOptionSet entry. Override individual fields rather
// than dropping inherited flags or filters.
fn selected_options(data: &Value, mode: &str, target: &str) -> CoreResult<Value> {
    let mut merged = serde_json::Map::new();
    let mut overlay = |node: &Value| -> CoreResult<()> {
        for value in [
            &node["externalNativeOptions"],
            &node["buildOption"]["externalNativeOptions"],
        ] {
            if !value.is_null() {
                merged.extend(
                    value
                        .as_object()
                        .ok_or_else(|| invalid("expected an object"))?
                        .clone(),
                );
            }
        }
        Ok(())
    };
    overlay(&data["buildOption"])?;
    for (list, selected) in [("buildOptionSet", mode), ("targets", target)] {
        if let Some(entries) = data[list].as_array() {
            for entry in entries.iter().filter(|e| e["name"] == selected) {
                overlay(entry)?;
            }
        }
    }
    Ok(Value::Object(merged))
}

fn configure_args(lines: &[String]) -> CoreResult<Vec<String>> {
    let mut words = Vec::new();
    for line in lines {
        if line.contains(['\0', '\r', '\n']) {
            return Err(invalid("multiline argument"));
        }
        words.extend(shell_words::split(line).map_err(invalid)?);
    }
    let mut args = Vec::new();
    let mut iter = words.into_iter();
    while let Some(mut arg) = iter.next() {
        if arg == "-D" || arg == "-U" {
            arg.push_str(&iter.next().ok_or_else(|| invalid("missing cache entry"))?);
        }
        if let Some(def) = arg.strip_prefix("-D").or_else(|| arg.strip_prefix("-U")) {
            let key = def.split(['=', ':']).next().unwrap_or_default();
            if key.is_empty()
                || !key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                || (arg.starts_with("-D") && !def.contains('='))
                || (arg.starts_with("-U") && key != def)
                || matches!(
                    key,
                    "OHOS_ARCH"
                        | "CMAKE_TOOLCHAIN_FILE"
                        | "CMAKE_MAKE_PROGRAM"
                        | "CMAKE_EXPORT_COMPILE_COMMANDS"
                        | "CMAKE_GENERATOR"
                        | "CMAKE_HOME_DIRECTORY"
                )
            {
                return Err(invalid(format!("invalid CMake option {key}")));
            }
        } else if !matches!(
            arg.as_str(),
            "-Wdev"
                | "-Wno-dev"
                | "-Werror=dev"
                | "-Wno-error=dev"
                | "-Wdeprecated"
                | "-Wno-deprecated"
                | "-Werror=deprecated"
                | "-Wno-error=deprecated"
                | "--warn-uninitialized"
                | "--no-warn-unused-cli"
                | "--debug-output"
                | "--trace"
                | "--trace-expand"
                | "--debug-find"
                | "--log-context"
        ) && !arg.strip_prefix("--log-level=").is_some_and(|level| {
            matches!(
                level,
                "ERROR" | "WARNING" | "NOTICE" | "STATUS" | "VERBOSE" | "DEBUG" | "TRACE"
            )
        }) {
            return Err(invalid(format!("unsupported configure argument {arg}")));
        }
        args.push(arg);
    }
    Ok(args)
}

impl Options {
    fn load(root: &Path, settings: &ToolchainSettings) -> CoreResult<Self> {
        let Some(profile) = root
            .ancestors()
            .take_while(|d| {
                settings
                    .native_workspace
                    .as_ref()
                    .is_none_or(|w| d.starts_with(w))
            })
            .map(|p| p.join("build-profile.json5"))
            .find(|p| p.is_file())
        else {
            return Ok(Self::default());
        };
        let text = fs::read_to_string(&profile).map_err(tools::failure)?;
        let data: Value = json5::from_str(text.trim_start_matches('\u{feff}')).map_err(invalid)?;
        let (mode, target) = settings
            .native_profile
            .as_ref()
            .map(|(m, t)| (m.as_str(), t.as_str()))
            .unwrap_or(("debug", "default"));
        let opts = selected_options(&data, mode, target)?;
        if let Some(path) = opts["path"].as_str() {
            let target = profile.parent().unwrap().join(path);
            let target = if target.is_dir() {
                target
            } else {
                target
                    .parent()
                    .ok_or_else(|| invalid("path"))?
                    .to_path_buf()
            };
            if target.canonicalize().map_err(invalid)? != root.canonicalize().map_err(invalid)? {
                return Ok(Self::default());
            }
        }
        Self::parse(&opts)
    }
    fn parse(opts: &Value) -> CoreResult<Self> {
        let mut abis = Vec::new();
        for abi in strings(&opts["abiFilters"])? {
            if !ABIS.contains(&abi.as_str()) {
                return Err(invalid(format!("unknown ABI {abi}")));
            }
            if !abis.contains(&abi) {
                abis.push(abi)
            }
        }
        let flags = |name: &str| -> CoreResult<Option<String>> {
            let text = strings(&opts[name])?.join(" ");
            if text.contains(['\0', '\r', '\n']) {
                return Err(invalid(name));
            }
            Ok((!text.is_empty()).then_some(text))
        };
        let args = configure_args(&strings(&opts["arguments"])?)?;
        let targets = strings(&opts["targets"])?;
        if targets.iter().any(|name| {
            name.is_empty()
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        }) {
            return Err(invalid("invalid native target"));
        }
        Ok(Self {
            targets,
            abis,
            args,
            cpp: flags("cppFlags")?,
            c: flags("cFlags")?,
        })
    }
}
struct Plan {
    configure: Command,
    dir: PathBuf,
    targets: Vec<String>,
}
fn plans(root: &Path, settings: &ToolchainSettings, host: bool) -> CoreResult<Vec<Plan>> {
    let options = if host {
        Options::default()
    } else {
        Options::load(root, settings)?
    };
    let ndk = CppNdkManager::ndk_root(settings);
    let cmake = if let Some(path) = &settings.cmake {
        Some(PathBuf::from(path)).filter(|p| p.is_absolute() && p.is_file())
    } else {
        CppNdkManager::resolve_ndk_tool(
            ndk.as_deref(),
            &["build-tools/cmake/bin"],
            &["cmake", "cmake.exe"],
        )
    }
    .ok_or_else(|| tools::failure("cmake not found in NDK or PATH"))?;
    let destination = root.join(OUT);
    let mut builds = Vec::new();
    if host {
        builds.push(("host", destination.join("host")))
    } else if options.abis.is_empty() {
        builds.push(("arm64-v8a", destination))
    } else {
        if ndk.is_none() {
            return Err(invalid("abiFilters require an OpenHarmony NDK"));
        }
        builds.extend(
            options
                .abis
                .iter()
                .map(|a| (a.as_str(), destination.join(a))),
        );
    }
    let tests = root.join("tests");
    let src = if host && tests.join("CMakeLists.txt").is_file() {
        tests.as_path()
    } else {
        root
    };
    builds
        .into_iter()
        .map(|(abi, dir)| {
            let mut cmd = Command::new(&cmake);
            cmd.arg("-S")
                .arg(src)
                .arg("-B")
                .arg(&dir)
                .arg("-DCMAKE_EXPORT_COMPILE_COMMANDS=ON");
            if host {
                cmd.arg("-DBUILD_TESTING=ON");
            } else {
                if let Some(ndk) = &ndk {
                    let tc = ndk.join("build/cmake/ohos.toolchain.cmake");
                    if !tc.is_file() {
                        return Err(tools::failure(format!("missing {}", tc.display())));
                    }
                    cmd.arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", tc.display()))
                        .arg(format!("-DOHOS_ARCH={abi}"));
                }
                cmd.args(&options.args);
                for (key, flags) in [("CXX", &options.cpp), ("C", &options.c)] {
                    if let Some(flags) = flags {
                        cmd.arg(format!("-DCMAKE_{key}_FLAGS={flags}"));
                    }
                }
            }
            if let Some(ndk) = &ndk {
                let ninja = ndk
                    .join("build-tools/cmake/bin")
                    .join(format!("ninja{}", env::consts::EXE_SUFFIX));
                if ninja.is_file() {
                    cmd.args(["-G", "Ninja"])
                        .arg(format!("-DCMAKE_MAKE_PROGRAM={}", ninja.display()));
                }
            }
            Ok(Plan {
                configure: cmd,
                targets: options.targets.clone(),
                dir,
            })
        })
        .collect()
}
pub(super) fn preview(root: &Path, settings: &ToolchainSettings) -> CoreResult<Command> {
    plans(root, settings, false)?
        .into_iter()
        .next()
        .map(|p| p.configure)
        .ok_or_else(|| invalid("no selected ABI"))
}

pub(super) fn run(
    action: LanguageBuildAction,
    job: &mut LanguageBuildRequest<'_>,
) -> CoreResult<LanguageBuildReport> {
    execute(action, job, false)
}

pub(super) fn refresh(job: &mut LanguageBuildRequest<'_>) -> CoreResult<LanguageBuildReport> {
    execute(LanguageBuildAction::Build, job, true)
}

fn execute(
    action: LanguageBuildAction,
    job: &mut LanguageBuildRequest<'_>,
    configure_only: bool,
) -> CoreResult<LanguageBuildReport> {
    let mut report = LanguageBuildReport::default();
    let host = action == LanguageBuildAction::Test;
    let root = job.root;
    let toolchain = job.toolchain;
    let verify = || {
        tools::ohos::check_paths(
            root,
            toolchain,
            &[
                "CMakeLists.txt",
                "tests/CMakeLists.txt",
                "build-profile.json5",
                OUT,
                "build/ohos-cpp/host",
                "build/ohos-cpp/arm64-v8a",
                "build/ohos-cpp/x86_64",
                "build/ohos-cpp/armeabi-v7a",
            ],
        )
    };
    verify()?;
    for Plan {
        mut configure,
        dir,
        targets,
    } in plans(root, job.toolchain, host)?
    {
        let mut parse = |line: &str| {
            if let Some(d) = tools::located_message(root, line) {
                report.diagnostics.push(d)
            }
        };
        if action != LanguageBuildAction::Clean {
            if !tools::stream(&mut configure, job, &mut parse)? {
                return Ok(report);
            }
        } else if !dir.join("CMakeCache.txt").is_file() {
            continue;
        }
        verify()?;
        if configure_only {
            report.artifacts.extend(tools::discover(&dir, true, |name| {
                name == "compile_commands.json"
            }));
            continue;
        }
        let mut build = Command::new(configure.get_program());
        build.arg("--build").arg(&dir);
        if let Some(jobs) = job.toolchain.build_jobs {
            build.arg("--parallel").arg(jobs.to_string());
        }
        if action == LanguageBuildAction::Clean {
            build.args(["--target", "clean"]);
        } else if !targets.is_empty() {
            build.arg("--target").args(targets);
        }
        if !tools::stream(&mut build, job, &mut parse)? {
            return Ok(report);
        }
        if host {
            let mut cmd = Command::new(
                Path::new(configure.get_program())
                    .with_file_name(format!("ctest{}", env::consts::EXE_SUFFIX)),
            );
            cmd.arg("--test-dir")
                .arg(&dir)
                .args(["--output-on-failure", "--no-tests=error"]);
            if !tools::stream(&mut cmd, job, &mut parse)? {
                return Ok(report);
            }
        }
        verify()?;
        if action == LanguageBuildAction::Build {
            report.artifacts.extend(tools::discover(&dir, true, |name| {
                name == "compile_commands.json" || name.ends_with(".so")
            }));
        }
    }
    report.success = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn active_mode_and_target_keep_inherited_options() {
        let profile = json!({
            "buildOption": {"externalNativeOptions":{"abiFilters":["x86_64"],"cppFlags":"-O0"}},
            "buildOptionSet":[{"name":"release","externalNativeOptions":{"cppFlags":"-O2"}}],
            "targets":[{"name":"other","externalNativeOptions":{"arguments":"-Bbad"}},
                       {"name":"phone","buildOption":{"externalNativeOptions":{
                           "arguments":"-Wno-dev -D KEY=V --log-level=STATUS -U OLD", "targets":["math","main"]}}}]
        });
        let opts =
            Options::parse(&selected_options(&profile, "release", "phone").unwrap()).unwrap();
        assert_eq!(opts.abis, ["x86_64"]);
        assert_eq!(opts.cpp.as_deref(), Some("-O2"));
        assert_eq!(opts.targets, ["math", "main"]);
        assert_eq!(
            opts.args,
            ["-Wno-dev", "-DKEY=V", "--log-level=STATUS", "-UOLD"]
        );
        assert!(Options::parse(&json!({"targets":["--clean-first"]})).is_err());
        assert!(Options::parse(&json!({"arguments":"-U CMAKE_TOOLCHAIN_FILE"})).is_err());
    }
    #[test]
    fn parses_profile_and_reserves_cmake_control_arguments() {
        let o=Options::parse(&json!({"abiFilters":["arm64-v8a","x86_64","x86_64"],"arguments":"-DFOO=\"a b\" -DHELLO=ON","cppFlags":["-std=c++17","-Wall"]})).unwrap();
        assert_eq!(o.abis, ["arm64-v8a", "x86_64"]);
        assert_eq!(o.args, ["-DFOO=a b", "-DHELLO=ON"]);
        assert_eq!(o.cpp.as_deref(), Some("-std=c++17 -Wall"));
        for arg in [
            "--build build",
            "-B/elsewhere",
            "-DOHOS_ARCH:STRING=bad",
            "-DCMAKE_TOOLCHAIN_FILE=bad",
            "-Pbad.cmake",
        ] {
            assert!(Options::parse(&json!({"arguments":arg})).is_err());
        }
        assert!(Options::parse(&json!({"abiFilters":["../invalid"]})).is_err());
    }
}

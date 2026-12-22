use super::*;

pub(super) fn flavor(req: &BuildRequest) -> CoreResult<Option<&str>> {
    let Some(at) = req.extra_args.iter().position(|s| s == "--flavor") else {
        return Ok(None);
    };
    let value = req
        .extra_args
        .get(at + 1)
        .filter(|s| {
            s.len() <= 128
                && s.starts_with(|c: char| c.is_ascii_alphabetic())
                && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
        .ok_or_else(|| invalid("Expected a Gradle product flavor after --flavor"))?;
    Ok(Some(value))
}

pub(super) fn capitalized(text: &str) -> String {
    let mut name = text.to_owned();
    name[..1].make_ascii_uppercase();
    name
}

pub(super) fn gradle(spec: &mut CommandSpec, task: String) -> CoreResult<()> {
    spec.program = spec.cwd.join(if cfg!(windows) {
        "gradlew.bat"
    } else {
        "gradlew"
    });
    if !spec.program.is_file() || spec.program.is_symlink() {
        return Err(invalid("Missing Android bridge Gradle wrapper"));
    }
    spec.args = vec!["--no-daemon".into(), "--console=plain".into(), task];
    Ok(())
}

pub(super) struct Signer {
    spec: CommandSpec,
    store: String,
    alias: String,
}

impl Signer {
    pub(super) fn resolve(target: Target, spec: &CommandSpec) -> CoreResult<Self> {
        let get = |name: &str| {
            spec.extra_env
                .iter()
                .rev()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
                .or_else(|| env::var(name).ok())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| invalid(format!("Configure {name} for Android signing")))
        };
        let store = get("ARKUIX_KEYSTORE")?;
        if !Path::new(&store).is_absolute() || !Path::new(&store).is_file() {
            return Err(invalid(
                "ARKUIX_KEYSTORE must be an absolute path to a keystore",
            ));
        }
        let alias = get("ARKUIX_KEY_ALIAS")?;
        if alias.starts_with('-') || alias.chars().any(char::is_control) {
            return Err(invalid("Invalid Android signing alias"));
        }
        for key in ["ARKUIX_STORE_PASS", "ARKUIX_KEY_PASS"] {
            if env::var_os(key).is_none_or(|v| v.is_empty()) {
                return Err(invalid(format!("Set {key} in the host environment")));
            }
        }
        let mut spec = spec.clone();
        spec.program = if target == Target::AndroidApk {
            let root = PathBuf::from(get("ANDROID_HOME")?).join("build-tools");
            std::fs::read_dir(root)
                .map_err(|e| invalid(e.to_string()))?
                .filter_map(Result::ok)
                .map(|entry| {
                    entry.path().join(if cfg!(windows) {
                        "apksigner.bat"
                    } else {
                        "apksigner"
                    })
                })
                .filter(|p| p.is_file())
                .max_by_key(|p| {
                    p.parent()
                        .unwrap()
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .split('.')
                        .map(|s| s.parse::<u32>().unwrap_or_default())
                        .collect::<Vec<_>>()
                })
                .ok_or_else(|| invalid("Install Android SDK build-tools with apksigner"))?
        } else {
            runner::resolve_executable(None, &["jarsigner"], &spec.extra_path_dirs)
                .ok_or_else(|| invalid("Install a JDK with jarsigner for AAB signing"))?
        };
        spec.extra_env
            .retain(|(k, _)| matches!(k.as_str(), "ANDROID_HOME" | "JAVA_HOME"));
        Ok(Self { spec, store, alias })
    }

    pub(super) fn sign(
        mut self,
        runner: &BuildRunner,
        req: &BuildRequest,
        target: Target,
        input: &Path,
        report: &mut BuildReport,
    ) -> CoreResult<PathBuf> {
        let dir = input
            .parent()
            .ok_or_else(|| invalid("Invalid Android artifact"))?;
        let temp = tempfile::tempdir_in(dir).map_err(|e| invalid(e.to_string()))?;
        let file = input.file_name().unwrap();
        let output = temp.path().join(file);
        let input = input.display().to_string();
        let out = output.display().to_string();
        let apk = target == Target::AndroidApk;
        // Only environment variable names appear on the command line and in logs.
        let args = if apk {
            vec![
                "sign",
                "--ks",
                &self.store,
                "--ks-key-alias",
                &self.alias,
                "--ks-pass",
                "env:ARKUIX_STORE_PASS",
                "--key-pass",
                "env:ARKUIX_KEY_PASS",
                "--out",
                &out,
                &input,
            ]
        } else {
            vec![
                "-keystore",
                &self.store,
                "-storepass:env",
                "ARKUIX_STORE_PASS",
                "-keypass:env",
                "ARKUIX_KEY_PASS",
                "-signedjar",
                &out,
                &input,
                &self.alias,
            ]
        };
        self.spec.args = args.into_iter().map(String::from).collect();
        execute(runner, req, target, &self.spec, report)?;
        if !report.success {
            return Ok(output);
        }
        self.spec.args = if apk {
            vec!["verify".into(), out]
        } else {
            vec!["-J-Duser.language=en".into(), "-verify".into(), out]
        };
        let start = report.logs.len();
        execute(runner, req, target, &self.spec, report)?;
        if !report.success {
            return Ok(output);
        }
        if !apk
            && !report.logs[start..]
                .iter()
                .any(|s| s.contains("jar verified."))
        {
            return Err(invalid("jarsigner did not confirm the AAB signature"));
        }
        let signed = dir.join("signed");
        if signed.is_symlink() {
            return Err(invalid("Refusing a linked Android signing directory"));
        }
        std::fs::create_dir_all(&signed).map_err(|e| invalid(e.to_string()))?;
        let dest = signed.join(file);
        std::fs::rename(output, &dest).map_err(|e| invalid(e.to_string()))?;
        Ok(dest)
    }
}

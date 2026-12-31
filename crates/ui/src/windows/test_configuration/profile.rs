//! Project-local test profiles. An empty target list has special meaning to
//! the runner (all suites), so a stale file or suite must never produce one.
use super::*;
use open_deveco_core::{TestId, TestSuite};
use std::{collections::BTreeSet, path::Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Scope {
    #[default]
    Package,
    File,
    Suite,
    Method,
}

impl Scope {
    pub(super) const ALL: [Self; 4] = [Self::Package, Self::File, Self::Suite, Self::Method];
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Package => "test_configuration.all",
            Self::File => "test_configuration.file",
            Self::Suite => "test_configuration.suite",
            Self::Method => "test_configuration.method",
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Package => "test_configuration.package",
            Self::File => self.key(),
            Self::Suite => "test_configuration.suite_name",
            Self::Method => "test_configuration.method_name",
        }
    }
    pub(super) fn visible(self, mode: Self) -> bool {
        match self {
            Self::Package => mode == Self::Package,
            Self::File => mode != Self::Package,
            Self::Suite => matches!(mode, Self::Suite | Self::Method),
            Self::Method => mode == Self::Method,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Profile {
    pub name: String,
    pub kind: TestKind,
    pub module: String,
    pub scope: Scope,
    pub package: String,
    pub file: String,
    pub suite: String,
    pub method: String,
    pub timeout: String,
    pub stress: String,
    pub options: TestOptions,
}

impl Profile {
    pub(super) fn new(kind: TestKind, module: String, mut options: TestOptions) -> Self {
        if kind == TestKind::LocalTest {
            options.skip_dependencies = false;
            options.only_test_package = false;
            options.capture_failures = false;
            options.random = false;
            options.stress = None;
            options.timeout_ms = None;
        }
        Self {
            name: String::new(),
            kind,
            module,
            scope: Scope::Package,
            package: String::new(),
            file: String::new(),
            suite: String::new(),
            method: String::new(),
            timeout: options
                .timeout_ms
                .map(|v| (v as f64 / 1000.).to_string())
                .unwrap_or_else(|| {
                    if kind == TestKind::LocalTest {
                        String::new()
                    } else {
                        "15".into()
                    }
                }),
            stress: options.stress.map(|v| v.to_string()).unwrap_or_default(),
            options,
        }
    }
    pub(super) fn title(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let target = self.field(self.scope).trim();
        if !target.is_empty() {
            return nsh_core::t!("test_configuration.tests_in", target = target);
        }
        let kind = match self.kind {
            TestKind::LocalTest => "testing.local",
            TestKind::OhosInstrumentTest => "testing.instrument",
        };
        let module = self.module.trim();
        if module.is_empty() {
            nsh_core::t!(kind)
        } else {
            format!("{module} · {}", nsh_core::t!(kind))
        }
    }
    pub(super) fn field(&self, field: Scope) -> &str {
        match field {
            Scope::Package => &self.package,
            Scope::File => &self.file,
            Scope::Suite => &self.suite,
            Scope::Method => &self.method,
        }
    }
    pub(super) fn set(&mut self, field: Scope, value: &str) {
        if self.field(field) == value {
            return;
        }
        match field {
            Scope::Package => self.package = value.into(),
            Scope::File => {
                self.file = value.into();
                self.suite.clear();
                self.method.clear();
            }
            Scope::Suite => {
                self.suite = value.into();
                self.method.clear();
            }
            Scope::Method => self.method = value.into(),
        }
    }
    pub(super) fn select_module(&mut self, module: &str) {
        if self.module != module {
            self.module = module.into();
            self.package.clear();
            self.file.clear();
            self.suite.clear();
            self.method.clear();
        }
    }
    fn matches(&self, s: &TestSuite) -> bool {
        s.kind == self.kind && s.module == self.module
    }

    pub(super) fn choices(&self, field: Scope, suites: &[TestSuite]) -> Vec<String> {
        let mut values = BTreeSet::new();
        for suite in suites.iter().filter(|s| !s.skipped && self.matches(s)) {
            match field {
                Scope::Package => {
                    for path in suite.file.ancestors().skip(1) {
                        if path.as_os_str().is_empty() {
                            break;
                        }
                        values.insert(path.to_string_lossy().into_owned());
                        if path.ends_with("src/test") || path.ends_with("src/ohosTest") {
                            break;
                        }
                    }
                }
                Scope::File => {
                    values.insert(suite.file.to_string_lossy().into_owned());
                }
                Scope::Suite if suite.file == Path::new(&self.file) => {
                    values.insert(suite.qualified_name());
                }
                Scope::Method
                    if suite.file == Path::new(&self.file)
                        && suite.qualified_name() == self.suite =>
                {
                    values.extend(
                        suite
                            .cases
                            .iter()
                            .filter(|c| !c.skipped)
                            .map(|c| c.name.clone()),
                    );
                }
                _ => {}
            }
        }
        values.into_iter().collect()
    }

    pub(super) fn options(&self) -> Result<TestOptions, &'static str> {
        let mut options = self.options.clone();
        options.stress = if self.stress.is_empty() {
            None
        } else {
            Some(
                self.stress
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("test_configuration.invalid_stress")?,
            )
        };
        options.timeout_ms = if self.timeout.is_empty() && self.kind == TestKind::LocalTest {
            None
        } else {
            let invalid = "test_configuration.invalid_timeout";
            let (whole, fraction) = self.timeout.split_once('.').unwrap_or((&self.timeout, ""));
            if fraction.len() > 3
                || !fraction.bytes().all(|b| b.is_ascii_digit())
                || !whole.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(invalid);
            }
            let ms = format!("{whole}{fraction:0<3}")
                .parse::<u64>()
                .map_err(|_| invalid)?;
            if !(1..=i32::MAX as u64).contains(&ms) {
                return Err(invalid);
            }
            Some(ms)
        };
        Ok(options)
    }

    pub(super) fn targets(&self, suites: &[TestSuite]) -> Result<Vec<TestId>, &'static str> {
        if self.module.is_empty() {
            return Err("test_configuration.missing_module");
        }
        if self.scope == Scope::Package {
            if self.package.trim().is_empty() {
                return Err("test_configuration.missing_package");
            }
        } else {
            if self.file.trim().is_empty() {
                return Err("test_configuration.missing_file");
            }
            if Scope::Suite.visible(self.scope) && self.suite.is_empty() {
                return Err("test_configuration.missing_suite");
            }
            if self.scope == Scope::Method && self.method.is_empty() {
                return Err("test_configuration.missing_method");
            }
        }
        let mut ids = vec![];
        let mut seen = BTreeSet::new();
        let mut duplicates = BTreeSet::new();
        for suite in suites.iter().filter(|s| !s.skipped && self.matches(s)) {
            let name = suite.qualified_name();
            if !seen.insert(name.clone()) {
                duplicates.insert(name.clone());
            }
            if self.scope == Scope::Package {
                if !suite.file.starts_with(&self.package) {
                    continue;
                }
            } else if suite.file != Path::new(&self.file) {
                continue;
            }
            if Scope::Suite.visible(self.scope) && name != self.suite {
                continue;
            }
            if matches!(self.scope, Scope::Package | Scope::File) && !suite.parents.is_empty() {
                continue;
            }
            if self.scope == Scope::Method {
                ids.extend(
                    suite
                        .cases
                        .iter()
                        .filter(|case| !case.skipped && case.name == self.method)
                        .map(|case| suite.id(Some(case))),
                );
            } else {
                ids.push(suite.id(None));
            }
        }
        if ids.is_empty() {
            return Err("testing.no_match");
        }
        if ids.iter().any(|id| duplicates.contains(&id.suite))
            || (Scope::Suite.visible(self.scope) && ids.len() != 1)
        {
            return Err("test_configuration.ambiguous");
        }
        Ok(ids)
    }
}

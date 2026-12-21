//! Translate IDE IDs into Hypium's filters and correlate report rows with
//! their source cases. Nothing in a test name is evaluated as program text.
use super::{Plan, identifier, invalid};
use open_deveco_core::{
    CoreResult, TestCase, TestId, TestKind, TestResult, TestRunRequest, TestStatus, TestSuite,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const TYPES: &[&str] = &[
    "function",
    "performance",
    "power",
    "reliability",
    "security",
    "global",
    "compatibility",
    "user",
    "standard",
    "safety",
    "resilience",
];
pub(super) const SIZES: &[&str] = &["small", "medium", "large"];
pub(super) const LEVELS: &[&str] = &["0", "1", "2", "3", "4"];

pub(super) fn scope(id: &TestId) -> CoreResult<String> {
    for text in std::iter::once(&id.suite).chain(id.case.iter()) {
        // # and comma delimit cases and alternative scopes. The local
        // Hvigor template also substitutes scope into a double-quoted string.
        if text.trim().is_empty()
            || text.trim() != text
            || text.starts_with('-')
            || !text
                .chars()
                .all(|c| c.is_alphanumeric() || " ._-:/()[]+'@".contains(c))
        {
            return Err(invalid("Invalid Hypium scope"));
        }
    }
    Ok(match &id.case {
        Some(case) => format!("{}#{case}", id.suite),
        None => id.suite.clone(),
    })
}

fn shell_arg(text: &str) -> String {
    if text
        .chars()
        .all(|c| c.is_alphanumeric() || "._-#,:/+".contains(c))
    {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\"'\"'"))
    }
}

fn runner(req: &TestRunRequest, module: &open_deveco_core::ModuleInfo) -> CoreResult<String> {
    const DEFAULT: &str = "OpenHarmonyTestRunner";
    let path = module.root.join("src/ohosTest/module.json5");
    if !path.try_exists().map_err(super::failure)? {
        return Ok(DEFAULT.into());
    }
    let path = path.canonicalize().map_err(super::failure)?;
    if !path.starts_with(req.project.root.canonicalize().map_err(super::failure)?)
        || !path.is_file()
    {
        return Err(invalid("Test runner manifest outside the project"));
    }
    let manifest: serde_json::Value = json5::from_str(&super::reports::load(&path)?)
        .map_err(|_| invalid("Invalid ohosTest module manifest"))?;
    let Some(item) = manifest["module"]
        .get("testRunner")
        .or_else(|| manifest.get("testRunner"))
    else {
        return Ok(DEFAULT.into());
    };
    let name = item
        .as_str()
        .or_else(|| item.get("name")?.as_str())
        .ok_or_else(|| invalid("Missing test runner name"))?;
    identifier(name).map(str::to_owned)
}

#[derive(Default)]
struct Options {
    tags: [Option<String>; 3],
    args: Vec<String>,
    wait_ms: u64,
}

impl Options {
    fn read(req: &TestRunRequest) -> CoreResult<Self> {
        let mut options = Self::default();
        let values = &req.options;
        for (i, (key, field, choices)) in [
            ("testType", &values.test_type, TYPES),
            ("size", &values.size, SIZES),
            ("level", &values.level, LEVELS),
        ]
        .into_iter()
        .enumerate()
        {
            let Some(value) = field.as_deref() else {
                continue;
            };
            if !choices.contains(&value) {
                return Err(invalid(format!("Invalid Hypium {key}")));
            }
            options.tags[i] = Some(value.into());
            options.push(key, value);
        }
        if let Some(n) = values.stress {
            if n == 0 {
                return Err(invalid("Hypium stress must be positive"));
            }
            options.push("stress", &n.to_string());
        }
        if values.random {
            options.push("random", "true");
        }
        if let Some(n) = values.timeout_ms {
            if n == 0 || n > i32::MAX as u64 {
                return Err(invalid("Invalid Hypium timeout"));
            }
            options.push("timeout", &n.to_string());
        }
        if values.capture_failures {
            options.push("snapshotWhenFail", "true");
        }
        options.wait_ms = values.timeout_ms.unwrap_or(300_000);
        Ok(options)
    }

    fn push(&mut self, name: &str, value: &str) {
        self.args.extend(["-s".into(), name.into(), value.into()]);
    }
    fn filtered(&self) -> bool {
        self.tags.iter().any(Option::is_some)
    }
    fn includes(&self, case: &TestCase) -> bool {
        self.tags
            .iter()
            .zip([&case.test_type, &case.size, &case.level])
            .all(|(wanted, actual)| {
                wanted.as_ref().is_none_or(|key| {
                    actual
                        .as_ref()
                        .is_some_and(|tags| tags.split(',').any(|v| v == key))
                })
            })
    }
}

struct Row<'a> {
    suite: &'a TestSuite,
    path: String,
    case: &'a TestCase,
}

#[derive(Default)]
pub(super) struct Selection<'a> {
    rows: Vec<Row<'a>>,
    constrained: bool,
    pub(super) runner: String,
    args: Vec<String>,
}

impl Selection<'_> {
    pub(super) fn append(&self, args: &mut Vec<String>) {
        args.extend(self.args.iter().cloned());
    }
    pub(super) fn skipped(&self) -> impl Iterator<Item = TestResult> {
        self.rows
            .iter()
            .filter(|v| v.case.skipped)
            .map(|v| TestResult {
                id: v.suite.id(Some(v.case)),
                status: TestStatus::Skipped,
                duration_ms: None,
                message: String::new(),
                location: Some((v.suite.file.clone(), v.case.line, 1)),
            })
    }
    pub(super) fn skipped_only(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|r| r.case.skipped)
    }
    /// Prefer an exactly named source case over the base of a generated row.
    /// Some reporters output only the innermost describe's name.
    pub(super) fn correlate(&self, item: &mut TestResult) -> bool {
        let Some(name) = item.id.case.as_deref() else {
            return !self.constrained;
        };
        let mut best = None;
        let mut score = 0;
        let mut ambiguous = false;
        for row in &self.rows {
            if row.path != item.id.suite && row.suite.name != item.id.suite {
                continue;
            }
            if !row.case.matches_name(name)
                || (row.case.name != name && row.suite.cases.iter().any(|other| other.name == name))
            {
                continue;
            }
            let priority =
                1 + 2 * u8::from(row.case.name == name) + u8::from(row.path == item.id.suite);
            if priority > score {
                score = priority;
                best = Some(row);
                ambiguous = false;
            } else if priority == score {
                ambiguous = true;
            }
        }
        let Some(row) = best.filter(|_| !ambiguous) else {
            return !self.constrained;
        };
        item.id.suite.clone_from(&row.path);
        if item.location.is_none() {
            item.location = Some((row.suite.file.clone(), row.case.line, 1));
        }
        !row.case.skipped || item.status == TestStatus::Skipped
    }
}

fn nested_scope(
    suite: &TestSuite,
    case: Option<&TestCase>,
    parts: &mut BTreeSet<String>,
) -> CoreResult<()> {
    parts.insert(scope(&suite.id(case))?);
    if let Some(root) = suite.parents.first() {
        // The SDK first gates the outer describe by the class component, then
        // matches full paths. An empty case admits that root without selecting
        // its unrelated tests (a bare root would select the whole subtree).
        parts.insert(format!("{root}#"));
    }
    Ok(())
}

fn descendant(test: &TestSuite, outer: &TestSuite) -> bool {
    test.file == outer.file
        && test.parents.starts_with(&outer.parents)
        && test.parents.get(outer.parents.len()) == Some(&outer.name)
}

pub(super) fn plan<'a>(
    req: &'a TestRunRequest,
    suites: &'a [TestSuite],
) -> CoreResult<Vec<Plan<'a>>> {
    identifier(&req.product)?;
    if req.debug.is_some() && (req.targets.len() != 1 || req.coverage) {
        return Err(invalid("Select one suite or case to debug"));
    }
    let options = Options::read(req)?;
    let mut groups = BTreeMap::new();
    for suite in suites {
        // Toolbar coverage never implicitly installs an instrument package.
        if req.coverage
            && req.group.is_none()
            && req.targets.is_empty()
            && suite.kind != TestKind::LocalTest
            || req
                .group
                .as_ref()
                .is_some_and(|(module, kind)| *module != suite.module || *kind != suite.kind)
        {
            continue;
        }
        groups
            .entry((&suite.module, suite.kind))
            .or_insert_with(Vec::new)
            .push(suite);
    }
    let mut plans = vec![];
    let mut resolved = BTreeSet::new();
    for ((module_name, kind), group) in groups {
        let module = req
            .project
            .modules
            .iter()
            .find(|m| &m.name == module_name)
            .ok_or_else(|| invalid("Unknown test module"))?;
        identifier(&module.name)?;
        let mut selected = BTreeMap::new();
        for target in req
            .targets
            .iter()
            .filter(|t| &t.module == module_name && t.kind == kind)
        {
            let mut matched = group
                .iter()
                .copied()
                .filter(|s| s.qualified_name() == target.suite);
            let Some(suite) = matched.next() else {
                continue;
            };
            if matched.next().is_some() {
                return Err(invalid("Ambiguous Hypium suite path"));
            }
            let case = if let Some(name) = &target.case {
                let exact = suite.cases.iter().any(|c| c.name == *name);
                let mut candidates = suite.cases.iter().filter(|c| {
                    if exact {
                        c.name == *name
                    } else {
                        c.matches_name(name)
                    }
                });
                let Some(case) = candidates.next() else {
                    continue;
                };
                if candidates.next().is_some() {
                    return Err(invalid("Ambiguous Hypium test name"));
                }
                Some(case)
            } else {
                None
            };
            resolved.insert(target);
            selected.insert(suite.id(case), Some((suite, case)));
        }
        if req.targets.is_empty() {
            selected.insert(
                TestId {
                    module: module_name.clone(),
                    kind,
                    suite: String::new(),
                    case: None,
                },
                None,
            );
        }
        for target in selected.values().copied() {
            if let Some((suite, case)) = target
                && selected.values().flatten().any(|(s, c)| {
                    c.is_none()
                        && (descendant(suite, s) || case.is_some() && std::ptr::eq(suite, *s))
                })
            {
                continue;
            }
            let mut selection = Selection {
                constrained: target.is_some() || options.filtered(),
                ..Default::default()
            };
            let mut parts = BTreeSet::new();
            for &suite in &group {
                let path = suite.qualified_name();
                for case in &suite.cases {
                    let included = options.includes(case)
                        && target.is_none_or(|(outer, one)| {
                            if let Some(one) = one {
                                std::ptr::eq(one, case)
                            } else {
                                std::ptr::eq(suite, outer) || descendant(suite, outer)
                            }
                        });
                    if !included {
                        continue;
                    }
                    selection.rows.push(Row {
                        suite,
                        path: path.clone(),
                        case,
                    });
                    if !case.skipped && options.filtered() {
                        nested_scope(suite, Some(case), &mut parts)?;
                    }
                }
            }
            if options.filtered() && selection.rows.is_empty() {
                if target.is_some() {
                    return Err(invalid("The selected test does not match the test filters"));
                }
                continue;
            }
            if let Some((suite, case)) = target
                && !options.filtered()
                && !selection.skipped_only()
            {
                nested_scope(suite, case, &mut parts)?;
            }
            let filter =
                (!parts.is_empty()).then(|| parts.into_iter().collect::<Vec<_>>().join(","));
            if kind == TestKind::OhosInstrumentTest && !selection.skipped_only() {
                selection.runner = runner(req, module)?;
                if let Some(filter) = &filter {
                    selection
                        .args
                        .extend(["-s".into(), "class".into(), shell_arg(filter)]);
                }
                selection.args.extend(options.args.iter().cloned());
                selection
                    .args
                    .extend(["-w".into(), options.wait_ms.to_string()]);
            }
            plans.push(Plan {
                module,
                kind,
                filter,
                selection,
            });
        }
    }
    if plans.is_empty() || resolved.len() != req.targets.iter().collect::<BTreeSet<_>>().len() {
        return Err(invalid(if options.filtered() {
            "No matching Hypium tests"
        } else {
            "Test not found. Refresh the test tree"
        }));
    }
    Ok(plans)
}

//! A small interpreter for the example language. Only parsed statements
//! contribute executable lines. The interpreter counts hits while running.
//! No source, user function names or strings are sent to a shell.
use open_deveco_plugin_sdk::{
    CoverageBranch, CoverageFile, CoverageFunction, CoverageLine, Response, ToolReport, Value,
    host, tool_report,
};
use std::collections::{BTreeMap, BTreeSet};

const SAMPLE: &str = "demo-tools/input/sample.demo";
const MAX_DEPTH: usize = 32;

pub(super) fn run() -> Result<Response, String> {
    let source = host::read_file(SAMPLE)?;
    let (coverage, _) = execute(&source)?;
    tool_report(ToolReport::Coverage {
        files: vec![coverage],
    })
}

type Block<'a> = Vec<(usize, Statement<'a>)>;

enum Statement<'a> {
    Hello(String),
    Call(&'a str),
    If {
        row: usize,
        condition: bool,
        yes: Block<'a>,
        no: Block<'a>,
    },
}

struct Function<'a> {
    row: usize,
    body: Block<'a>,
}

fn execute(source: &str) -> Result<(CoverageFile, String), String> {
    let mut run = Run::default();
    run.file.path = SAMPLE.into();
    let mut functions = BTreeMap::new();
    if source.lines().count() > 4096 {
        return Err("Demo coverage supports at most 4096 lines".into());
    }
    let mut lines = source.lines().enumerate().filter_map(|(index, text)| {
        let text = text.trim();
        (!text.is_empty() && !text.starts_with("//")).then_some((index as u32 + 1, text))
    });
    while let Some((line, declaration)) = lines.next() {
        let name = declaration
            .strip_prefix("fn ")
            .and_then(|s| s.strip_suffix('{'))
            .and_then(|s| s.trim().strip_suffix("()"))
            .map(str::trim)
            .filter(|name| identifier(name) && *name != "hello")
            .ok_or_else(|| format!("Expected fn name() {{ on line {line}"))?;
        let row = run.file.functions.len();
        run.file.functions.push(CoverageFunction {
            line,
            name: name.to_string(),
            hits: 0,
        });
        let (body, _) = parse_block(&mut lines, &mut run.file, 0, false)?;
        if functions.insert(name, Function { row, body }).is_some() {
            return Err(format!("Duplicate function on line {line}"));
        }
    }
    let entry = if functions.len() == 1 {
        // A one-function sample also serves as a standalone unit test.
        *functions.keys().next().unwrap()
    } else {
        "main"
    };
    run.call(&functions, entry, 0)?;
    Ok((run.file, run.output))
}

fn identifier(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|ch: char| ch == '_' || ch.is_alphabetic())
        && name.chars().all(|ch| ch == '_' || ch.is_alphanumeric())
}

/// One statement per line. The closing delimiter tells the caller whether
/// a second block follows. Parse both arms so that missed lines are retained.
fn parse_block<'a>(
    lines: &mut impl Iterator<Item = (u32, &'a str)>,
    file: &mut CoverageFile,
    depth: usize,
    allow_else: bool,
) -> Result<(Block<'a>, bool), String> {
    if depth > MAX_DEPTH {
        return Err("Demo blocks nested too deeply".into());
    }
    let mut block = Vec::new();
    while let Some((line, source)) = lines.next() {
        if source == "}" || allow_else && source == "} else {" {
            return Ok((block, source != "}"));
        }
        let row = file.lines.len();
        file.lines.push(CoverageLine { line, hits: 0 });
        let source = source.strip_suffix(';').unwrap_or(source).trim_end();
        let invalid = || format!("Unsupported demo statement on line {line}");
        let statement =
            if let Some(condition) = source.strip_prefix("if ").and_then(|s| s.strip_suffix('{')) {
                let condition = match condition.trim() {
                    "true" | "(true)" => true,
                    "false" | "(false)" => false,
                    _ => return Err(invalid()),
                };
                let row = file.branches.len();
                file.branches.push(CoverageBranch {
                    line,
                    total: 2,
                    covered: 0,
                });
                let (yes, has_else) = parse_block(lines, file, depth + 1, true)?;
                let no = if has_else {
                    parse_block(lines, file, depth + 1, false)?.0
                } else {
                    Vec::new()
                };
                Statement::If {
                    row,
                    condition,
                    yes,
                    no,
                }
            } else if let Some(arg) = source
                .strip_prefix("hello(")
                .and_then(|s| s.strip_suffix(')'))
            {
                let Ok(Value::String(message)) = arg.parse::<Value>() else {
                    return Err(invalid());
                };
                Statement::Hello(message)
            } else if let Some(name) = source.strip_suffix("()").filter(|s| identifier(s)) {
                Statement::Call(name)
            } else {
                return Err(invalid());
            };
        block.push((row, statement));
    }
    Err("Unclosed demo block".into())
}

#[derive(Default)]
struct Run {
    file: CoverageFile,
    output: String,
    edges: BTreeSet<(usize, bool)>,
    steps: usize,
}

impl Run {
    fn call(
        &mut self,
        functions: &BTreeMap<&str, Function<'_>>,
        name: &str,
        depth: usize,
    ) -> Result<(), String> {
        let function = functions
            .get(name)
            .ok_or_else(|| format!("Unknown demo function: {name}"))?;
        self.file.functions[function.row].hits += 1;
        self.block(functions, &function.body, depth)
    }

    fn block(
        &mut self,
        functions: &BTreeMap<&str, Function<'_>>,
        body: &Block<'_>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("Demo call depth exceeded".into());
        }
        for (row, statement) in body {
            self.steps += 1;
            if self.steps > 8192 {
                return Err("Demo execution budget exhausted".into());
            }
            self.file.lines[*row].hits += 1;
            match statement {
                Statement::Hello(value) => {
                    if self.output.len() + value.len() + 8 > 64 << 10 {
                        return Err("Demo output too large".into());
                    }
                    self.output.push_str("Hello, ");
                    self.output.push_str(value);
                    self.output.push('\n');
                }
                Statement::Call(name) => self.call(functions, name, depth + 1)?,
                Statement::If {
                    row,
                    condition,
                    yes,
                    no,
                } => {
                    if self.edges.insert((*row, *condition)) {
                        self.file.branches[*row].covered += 1;
                    }
                    self.block(functions, if *condition { yes } else { no }, depth + 1)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_function_is_a_standalone_entry() {
        let (file, output) = execute("fn greet() {\n  hello(\"你好\")\n}\n").unwrap();
        assert_eq!(output, "Hello, 你好\n");
        assert_eq!(file.lines, [CoverageLine { line: 2, hits: 1 }]);
        assert_eq!(
            file.functions,
            [CoverageFunction {
                line: 1,
                name: "greet".into(),
                hits: 1
            }]
        );
        assert!(file.branches.is_empty());
    }

    #[test]
    fn calls_edges_and_misses_are_recorded_during_execution() {
        let (file, output) = execute(
            r#"fn unused() {
    hello("unused")
}
fn greet() {
    if false {
        hello("no")
    } else {
        hello("yes")
    }
}
fn main() {
    // comments are not executable
    greet()
    greet()
}"#,
        )
        .unwrap();
        assert_eq!(output, "Hello, yes\nHello, yes\n");
        assert_eq!(
            file.functions.iter().map(|f| f.hits).collect::<Vec<_>>(),
            [0, 2, 1]
        );
        assert_eq!(
            file.lines
                .iter()
                .map(|l| (l.line, l.hits))
                .collect::<Vec<_>>(),
            [(2, 0), (5, 2), (6, 0), (8, 2), (13, 1), (14, 1)]
        );
        assert_eq!(
            file.branches,
            [CoverageBranch {
                line: 5,
                total: 2,
                covered: 1
            }]
        );
    }

    #[test]
    fn invalid_programs_cannot_publish_partial_coverage() {
        for source in [
            "",
            "fn main() {\nmain()\n}",
            "fn main() {\nhello(1)\n}",
            "fn main() {\nunknown()\n}",
            "fn main() {\nif true {\n}",
        ] {
            assert!(execute(source).is_err(), "{source}");
        }
    }
}

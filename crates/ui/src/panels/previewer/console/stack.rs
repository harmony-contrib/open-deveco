//! Group preview error stack frames without mixing separate exceptions or
//! preview viewports. Each line keeps its index into the log buffer so
//! navigation can follow filtering, selection and rotation.
use crate::store::hilog;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub line_index: usize,
    pub symbol: Option<String>,
    pub path: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stack {
    pub start_line: usize,
    pub header_line: Option<usize>,
    pub viewport: Option<usize>,
    pub frames: Vec<Frame>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Parsed {
    pub stacks: Vec<Stack>,
    /// Log line index -> owning exception stack, including its header and
    /// `Stacktrace:` marker lines.
    pub line_stack: Vec<Option<usize>>,
    /// Log line index -> frame index in the owning stack.
    pub line_frame: Vec<Option<usize>>,
}

impl Parsed {
    pub(super) fn parse<S: AsRef<str>>(lines: &[S]) -> Self {
        let mut parsed = Self {
            stacks: Vec::new(),
            line_stack: vec![None; lines.len()],
            line_frame: vec![None; lines.len()],
        };
        // An exception stack stays open per preview viewport. Logs from other
        // viewports cannot steal frames or close a stack they are not part of.
        let mut current: std::collections::HashMap<Option<usize>, usize> =
            std::collections::HashMap::new();
        for (line_index, line) in lines.iter().enumerate() {
            let (viewport, rest) = split_prefix(line.as_ref());
            let trimmed = rest.trim();
            if trimmed.is_empty() {
                continue;
            }
            if is_error_start(trimmed) {
                let stack = parsed.push_stack(line_index, Some(line_index), viewport);
                parsed.line_stack[line_index] = Some(stack);
                current.insert(viewport, stack);
                continue;
            }
            if is_stack_marker(trimmed) {
                let stack = match current.get(&viewport).copied() {
                    Some(stack) => stack,
                    None => {
                        let stack = parsed.push_stack(line_index, Some(line_index), viewport);
                        current.insert(viewport, stack);
                        stack
                    }
                };
                parsed.line_stack[line_index] = Some(stack);
                continue;
            }
            if is_error_message(trimmed) {
                let stack = match current.get(&viewport).copied() {
                    Some(stack) if parsed.stacks[stack].frames.is_empty() => stack,
                    _ => {
                        let stack = parsed.push_stack(line_index, Some(line_index), viewport);
                        current.insert(viewport, stack);
                        stack
                    }
                };
                parsed.line_stack[line_index] = Some(stack);
                continue;
            }
            if let Some(frame) = parse_frame(line_index, trimmed) {
                let stack = match current.get(&viewport).copied() {
                    Some(stack) => stack,
                    None => {
                        let stack = parsed.push_stack(line_index, None, viewport);
                        current.insert(viewport, stack);
                        stack
                    }
                };
                let frame_index = parsed.stacks[stack].frames.len();
                parsed.stacks[stack].frames.push(frame);
                parsed.line_stack[line_index] = Some(stack);
                parsed.line_frame[line_index] = Some(frame_index);
                continue;
            }
            if trimmed.starts_with("at ") || trimmed.starts_with("at\t") {
                // A native/non-source frame stays part of the current stack
                // without becoming a navigable source frame.
                continue;
            }
            // Any unrelated line ends the current exception for that viewport;
            // a later frame without a new header must start its own stack.
            current.remove(&viewport);
        }
        parsed
    }

    fn push_stack(
        &mut self,
        start_line: usize,
        header_line: Option<usize>,
        viewport: Option<usize>,
    ) -> usize {
        let index = self.stacks.len();
        self.stacks.push(Stack {
            start_line,
            header_line,
            viewport,
            frames: Vec::new(),
        });
        index
    }

    #[cfg(test)]
    pub(super) fn stack_for_line(&self, line: usize) -> Option<usize> {
        self.line_stack.get(line).copied().flatten()
    }
}

fn split_prefix(line: &str) -> (Option<usize>, &str) {
    if let Some(rest) = line.strip_prefix('[')
        && let Some(end) = rest.find(']')
        && end > 0
        && rest[..end].bytes().all(|b| b.is_ascii_digit())
        && let Ok(index) = rest[..end].parse::<usize>()
    {
        return (Some(index.saturating_sub(1)), rest[end + 1..].trim_start());
    }
    (None, line)
}

fn is_error_start(line: &str) -> bool {
    const NAMED_ERRORS: [&str; 8] = [
        "TypeError:",
        "RangeError:",
        "ReferenceError:",
        "SyntaxError:",
        "EvalError:",
        "URIError:",
        "AggregateError:",
        "Exception:",
    ];
    line.starts_with("Uncaught")
        || line.starts_with("FATAL")
        || line.starts_with("Error name:")
        || line.starts_with("Error:")
        || NAMED_ERRORS.iter().any(|prefix| line.starts_with(prefix))
        || (line.starts_with("ArkCompiler:") && line.contains("Error"))
        || line.contains(" Uncaught ")
}

fn is_stack_marker(line: &str) -> bool {
    line.to_ascii_lowercase().starts_with("stacktrace")
}

fn is_error_message(line: &str) -> bool {
    line.starts_with("Error message:") || line.starts_with("Error message :")
}

fn parse_frame(line_index: usize, line: &str) -> Option<Frame> {
    if !line.starts_with("at ") && !line.starts_with("at\t") {
        return None;
    }
    let (range, link) = hilog::location_range(line)?;
    let prefix = line[..range.start].trim();
    let symbol = prefix
        .strip_prefix("at")
        .unwrap_or(prefix)
        .trim_end_matches('(')
        .trim();
    Some(Frame {
        line_index,
        symbol: (!symbol.is_empty()).then(|| symbol.to_owned()),
        path: link.path().to_owned(),
        line: link.line(),
        column: link.column(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(values: &[&str]) -> Vec<String> {
        values.iter().map(|line| format!("[1] {line}")).collect()
    }

    #[test]
    fn separates_multiple_exceptions_and_keeps_exact_locations() {
        let log = vec![
            "[1] Uncaught TypeError: first".to_owned(),
            "[1] Stacktrace:".to_owned(),
            "[1]   at render (pages/First.ets:8:2)".to_owned(),
            "[1]   at build (lib/Shared.ets:19:7)".to_owned(),
            "[1] Uncaught RangeError: second".to_owned(),
            "[1] Stacktrace:".to_owned(),
            "[1]   at click (pages/Second.ets:42:11)".to_owned(),
        ];
        let parsed = Parsed::parse(&log);
        assert_eq!(parsed.stacks.len(), 2);
        assert_eq!(parsed.stack_for_line(0), Some(0));
        assert_eq!(parsed.stack_for_line(3), Some(0));
        assert_eq!(parsed.stack_for_line(4), Some(1));
        assert_eq!(parsed.stack_for_line(6), Some(1));
        let first = &parsed.stacks[0];
        assert_eq!(first.header_line, Some(0));
        assert_eq!(
            first.frames,
            vec![
                Frame {
                    line_index: 2,
                    symbol: Some("render".into()),
                    path: "pages/First.ets".into(),
                    line: 8,
                    column: 2,
                },
                Frame {
                    line_index: 3,
                    symbol: Some("build".into()),
                    path: "lib/Shared.ets".into(),
                    line: 19,
                    column: 7,
                },
            ]
        );
        let second = &parsed.stacks[1];
        assert_eq!(second.frames.len(), 1);
        assert_eq!(second.frames[0].line_index, 6);
        assert_eq!(
            (
                second.frames[0].path.as_str(),
                second.frames[0].line,
                second.frames[0].column
            ),
            ("pages/Second.ets", 42, 11)
        );
    }

    #[test]
    fn interleaved_viewports_and_unrelated_lines_do_not_cross_stacks() {
        let log = vec![
            "[1] Uncaught Error: phone".to_owned(),
            "[1] Stacktrace:".to_owned(),
            "[1] at first (active.ets:2:3)".to_owned(),
            "[2] Console build".to_owned(),
            "[2] Uncaught Error: tablet".to_owned(),
            "[2] Stacktrace:".to_owned(),
            "[2] at second (inactive.rs:4:5)".to_owned(),
            "[1] at third (active.ets:6:7)".to_owned(),
            "[1] Console break".to_owned(),
            "[1] at fourth (inactive.rs:8:9)".to_owned(),
        ];
        let parsed = Parsed::parse(&log);
        let stacks: Vec<_> = parsed
            .stacks
            .iter()
            .map(|stack| {
                stack
                    .frames
                    .iter()
                    .map(|frame| frame.path.as_str())
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(
            stacks,
            vec![
                vec!["active.ets", "active.ets"],
                vec!["inactive.rs"],
                vec!["inactive.rs"],
            ]
        );
        assert_eq!(parsed.stacks[0].viewport, Some(0));
        assert_eq!(parsed.stacks[1].viewport, Some(1));
        assert_eq!(parsed.stacks[2].viewport, Some(0));
    }

    #[test]
    fn error_name_and_message_belong_to_one_stack_and_native_frames_are_ignored() {
        let log = vec![
            "[1] Error name:TypeError".to_owned(),
            "[1] Error message:cannot read property".to_owned(),
            "[1] Stacktrace:".to_owned(),
            "[1] at render (entry/src/main/ets/pages/Index.ets:42:10)".to_owned(),
            "[1] at native (native)".to_owned(),
        ];
        let parsed = Parsed::parse(&log);
        assert_eq!(parsed.stacks.len(), 1);
        assert_eq!(parsed.stacks[0].frames.len(), 1);
        assert_eq!(parsed.stack_for_line(0), Some(0));
        assert_eq!(parsed.stack_for_line(1), Some(0));
        assert_eq!(parsed.stack_for_line(2), Some(0));
        let frame = &parsed.stacks[0].frames[0];
        assert_eq!(
            (
                frame.path.as_str(),
                frame.line,
                frame.column,
                frame.symbol.as_deref()
            ),
            ("entry/src/main/ets/pages/Index.ets", 42, 10, Some("render"))
        );
    }

    #[test]
    fn implicit_frames_without_a_header_form_their_own_stack() {
        let parsed = Parsed::parse(&lines(&[
            "at first (active.ets:1:1)",
            "at second (active.ets:2:1)",
        ]));
        assert_eq!(parsed.stacks.len(), 1);
        assert_eq!(parsed.stacks[0].header_line, None);
        assert_eq!(parsed.stacks[0].frames.len(), 2);
        assert_eq!(parsed.stacks[0].frames[1].line, 2);
        assert_eq!(parsed.stacks[0].frames[1].column, 1);
    }
}

//! One line at a time, with a stack of begin/end or begin/while frames.
//! Match candidates are local to a line. Emitted ranges are global UTF-8.
use super::{
    Block, Capture, Context, Grammar, MAX_DEPTH,
    expression::{Expression, Hit},
};
use onig::Region;
use open_deveco_core::PluginHighlight;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

const MAX_TOKENS: usize = 32768;
const MAX_LINE_BYTES: usize = 16384;

struct Frame<'a> {
    context: Context,
    boundary: Option<(&'a Block, Expression)>,
    outer: String,
    content: String,
}

struct Scanner<'a> {
    grammar: &'a Grammar,
    output: Vec<PluginHighlight>,
    region: Region,
    started: Instant,
    remaining: usize,
}

#[derive(Clone, Copy)]
struct Line<'a> {
    text: &'a str,
    offset: usize,
    depth: usize,
}

pub(super) fn scan(grammar: &Grammar, text: &str) -> Result<Vec<PluginHighlight>, String> {
    if text.len() > 512 * 1024 {
        return Err("grammar document limit exceeded".into());
    }
    let mut scanner = Scanner {
        grammar,
        output: Vec::new(),
        region: Region::new(),
        started: Instant::now(),
        remaining: 250_000,
    };
    scanner.fragment(text, 0, 0, "", 0)?;
    Ok(scanner.output)
}

fn expanded(name: &str, line: &str, hit: &Hit) -> String {
    if !name.contains('$') {
        return name.into();
    }
    let mut output = String::new();
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '$' {
            output.push(ch);
            continue;
        }
        let braced = chars.next_if_eq(&'{').is_some();
        let mut digits = String::new();
        while let Some(d) = chars.next_if(char::is_ascii_digit) {
            digits.push(d);
        }
        let transform = if braced {
            chars.by_ref().take_while(|c| *c != '}').collect::<String>()
        } else {
            String::new()
        };
        if let Some(value) = digits.parse().ok().and_then(|i| hit.group(line, i)) {
            let value = value.trim_start_matches('.');
            if value.len() > 160 || value.chars().any(char::is_control) {
                continue;
            }
            match transform.as_str() {
                ":/downcase" => output.push_str(&value.to_lowercase()),
                ":/upcase" => output.push_str(&value.to_uppercase()),
                _ => output.push_str(value),
            }
        }
        if output.len() > 160 {
            return String::new();
        }
    }
    output
}

impl<'a> Scanner<'a> {
    fn budget(&mut self) -> Result<(), String> {
        if self.remaining == 0 || self.started.elapsed() > Duration::from_millis(150) {
            return Err("grammar scan budget exceeded".into());
        }
        self.remaining -= 1;
        Ok(())
    }

    fn emit(&mut self, base: usize, span: Range<usize>, scope: &str) -> Result<(), String> {
        if span.is_empty() || scope.is_empty() {
            return Ok(());
        }
        let range = base + span.start..base + span.end;
        if let Some(last) = self.output.last_mut() {
            if last.range.end > range.start {
                return Err("overlapping grammar spans".into());
            }
            if last.scope == scope && last.range.end == range.start {
                last.range.end = range.end;
                return Ok(());
            }
        }
        if self.output.len() >= MAX_TOKENS {
            return Err("grammar token limit exceeded".into());
        }
        self.output.push(PluginHighlight {
            range,
            scope: scope.into(),
        });
        Ok(())
    }

    // Split at every participating group's endpoints. Inner captures win.
    // Ignore captures outside group zero (for example, positive lookbehind).
    fn paint(
        &mut self,
        line: Line<'_>,
        hit: &Hit,
        scope: &str,
        captures: &[Capture],
    ) -> Result<(), String> {
        if captures.is_empty() {
            return self.emit(line.offset, hit.span.clone(), scope);
        }
        let mut edges = vec![hit.span.start, hit.span.end];
        let mut spans = Vec::new();
        for cap in captures {
            let Some(Some(span)) = hit.groups.get(cap.group) else {
                continue;
            };
            if span.start < hit.span.start || span.end > hit.span.end || span.is_empty() {
                continue;
            }
            edges.extend([span.start, span.end]);
            spans.push((span, cap));
        }
        edges.sort_unstable();
        edges.dedup();
        spans.sort_by_key(|(span, cap)| (span.len(), std::cmp::Reverse(cap.group)));
        for pair in edges.windows(2) {
            let range = pair[0]..pair[1];
            let Some((_, cap)) = spans.iter().find(|(span, _)| span.contains(&range.start)) else {
                self.emit(line.offset, range, scope)?;
                continue;
            };
            let name = expanded(&cap.scope, line.text, hit);
            let name = if name.is_empty() { scope } else { &name };
            if let Some(context) = cap.context {
                self.fragment(
                    &line.text[range.clone()],
                    line.offset + range.start,
                    context,
                    name,
                    line.depth + 1,
                )?;
            } else {
                self.emit(line.offset, range, name)?;
            }
        }
        Ok(())
    }

    fn search(
        &mut self,
        expr: &Expression,
        line: Line<'_>,
        cursor: usize,
    ) -> Result<Option<Rc<Hit>>, String> {
        self.budget()?;
        Ok(expr
            .search(line.text, cursor, line.offset == 0, &mut self.region)?
            .map(Rc::new))
    }

    fn fragment(
        &mut self,
        text: &str,
        base: usize,
        context: Context,
        inherited: &str,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 8 {
            return Err("capture retokenization depth exceeded".into());
        }
        let mut stack = vec![Frame {
            context,
            boundary: None,
            outer: String::new(),
            content: inherited.into(),
        }];
        let mut offset = base;
        for text in text.split_inclusive('\n') {
            if text.len() > MAX_LINE_BYTES {
                return Err("grammar line length limit exceeded".into());
            }
            self.line(
                Line {
                    text,
                    offset,
                    depth,
                },
                &mut stack,
            )?;
            offset += text.len();
        }
        Ok(())
    }

    fn line(&mut self, line: Line<'_>, stack: &mut Vec<Frame<'a>>) -> Result<(), String> {
        let grammar = self.grammar;
        let mut cursor = 0;
        // Continuations are checked from the outermost frame, only at the
        // beginning of a new line. An unmatched prefix also closes children.
        for i in 1..stack.len() {
            let frame = &stack[i];
            let Some((block, expr)) = &frame.boundary else {
                continue;
            };
            if !block.continuation {
                continue;
            }
            let Some(hit) = self
                .search(expr, line, cursor)?
                .filter(|h| h.span.start == cursor)
            else {
                stack.truncate(i);
                break;
            };
            self.paint(line, &hit, &frame.outer, &block.captures)?;
            cursor = hit.span.end;
        }
        // None = not searched. Some(None) = no match in the remaining line.
        let mut memo: Vec<Option<Option<Rc<Hit>>>> = vec![None; grammar.rules.len()];
        let mut zero_width = 0;
        while cursor < line.text.len() {
            self.budget()?;
            let frame = stack.last().ok_or("empty grammar stack")?;
            let mut best = None;
            let mut end_last = false;
            if let Some((block, expr)) = &frame.boundary
                && !block.continuation
            {
                best = self.search(expr, line, cursor)?.map(|hit| (hit, None));
                end_last = block.end_last;
            }
            for &id in &grammar.contexts[frame.context] {
                let expr = &grammar.rules[id].expression;
                let saved = &mut memo[id];
                if expr.anchored
                    || saved.is_none()
                    || saved
                        .as_ref()
                        .and_then(|v| v.as_ref())
                        .is_some_and(|h| h.span.start < cursor)
                {
                    *saved = Some(self.search(expr, line, cursor)?);
                }
                let Some(Some(hit)) = saved.as_ref() else {
                    continue;
                };
                let earlier = best.as_ref().is_none_or(|(prev, rule)| {
                    hit.span.start < prev.span.start
                        || (rule.is_none() && end_last && hit.span.start == prev.span.start)
                });
                if earlier {
                    best = Some((hit.clone(), Some(id)));
                }
                if hit.span.start == cursor {
                    break;
                }
            }
            let Some((hit, rule)) = best else {
                self.emit(line.offset, cursor..line.text.len(), &frame.content)?;
                break;
            };
            self.emit(line.offset, cursor..hit.span.start, &frame.content)?;
            if hit.span.end == cursor {
                zero_width += 1;
                if zero_width > MAX_DEPTH {
                    return Err("grammar made no progress".into());
                }
            } else {
                zero_width = 0;
            }
            cursor = hit.span.end;
            if let Some(id) = rule {
                let rule = &grammar.rules[id];
                if hit.span.is_empty() && rule.block.is_none() {
                    return Err("empty token match".into());
                }
                let outer = if rule.scope.is_empty() {
                    frame.content.clone()
                } else {
                    expanded(&rule.scope, line.text, &hit)
                };
                self.paint(line, &hit, &outer, &rule.captures)?;
                if let Some(block) = &rule.block {
                    if stack.len() >= MAX_DEPTH {
                        return Err("grammar frame depth exceeded".into());
                    }
                    let content = if block.content.is_empty() {
                        outer.clone()
                    } else {
                        expanded(&block.content, line.text, &hit)
                    };
                    let boundary = block.boundary.resolve(line.text, &hit)?;
                    stack.push(Frame {
                        context: block.context,
                        boundary: Some((block, boundary)),
                        outer,
                        content,
                    });
                }
            } else {
                let frame = stack.pop().ok_or("unbalanced grammar")?;
                let (block, _) = frame.boundary.ok_or("missing end rule")?;
                self.paint(line, &hit, &frame.outer, &block.captures)?;
            }
        }
        Ok(())
    }
}

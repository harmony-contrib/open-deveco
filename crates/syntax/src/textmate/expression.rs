//! Separate Oniguruma expressions preserve numbering, lookarounds and local
//! backreferences. Limits apply per invocation, never to global engine state.
use std::ops::Range;
use std::sync::Arc;

use super::MAX_CAPTURES;
use onig::{MatchParam, Regex, RegexOptions, Region, SearchOptions, Syntax};

pub(super) struct Hit {
    pub span: Range<usize>,
    pub groups: Vec<Option<Range<usize>>>,
}

impl Hit {
    pub fn group<'a>(&self, line: &'a str, index: usize) -> Option<&'a str> {
        line.get(self.groups.get(index)?.clone()?)
    }
}

#[derive(Clone)]
pub(super) struct Expression {
    regex: Arc<Regex>,
    pub anchored: bool,
    initial: bool,
}

impl Expression {
    pub fn new(source: &str) -> Result<Self, String> {
        let regex = Regex::with_options(
            source,
            RegexOptions::REGEX_OPTION_CAPTURE_GROUP,
            Syntax::default(),
        )
        .map_err(|e| format!("invalid Oniguruma expression: {e}"))?;
        if regex.captures_len() > MAX_CAPTURES {
            return Err("too many regex capture groups".into());
        }
        Ok(Self {
            regex: Arc::new(regex),
            anchored: source.contains(r"\G"),
            initial: source.starts_with(r"\A"),
        })
    }

    pub fn search(
        &self,
        line: &str,
        from: usize,
        initial: bool,
        region: &mut Region,
    ) -> Result<Option<Hit>, String> {
        if self.initial && !initial {
            return Ok(None);
        }
        if !line.is_char_boundary(from) {
            return Err("invalid grammar search offset".into());
        }
        let mut params = MatchParam::default();
        params.set_match_stack_limit(16384);
        params.set_retry_limit_in_match(20000);
        region.clear();
        let found = self
            .regex
            .search_with_param(
                line,
                from,
                line.len(),
                SearchOptions::SEARCH_OPTION_NONE,
                Some(region),
                params,
            )
            .map_err(|e| format!("grammar search failed: {e}"))?;
        if found.is_none() {
            return Ok(None);
        }
        let mut groups = Vec::with_capacity(region.len());
        for index in 0..region.len() {
            let range = region.pos(index).map(|(start, end)| start..end);
            if range
                .as_ref()
                .is_some_and(|span| line.get(span.clone()).is_none())
            {
                return Err("capture splits a UTF-8 character".into());
            }
            groups.push(range);
        }
        let span = groups
            .first()
            .cloned()
            .flatten()
            .ok_or("missing grammar match")?;
        if span.start < from {
            return Err("backwards grammar match".into());
        }
        Ok(Some(Hit { span, groups }))
    }
}

enum Part {
    Literal(String),
    Group(usize),
}

pub(super) struct Boundary {
    compiled: Option<Expression>,
    parts: Vec<Part>,
}

impl Boundary {
    // Only unescaped references in an end/while expression refer to begin.
    // The matched delimiter must be inserted as literal data, never regex.
    pub fn compile(source: &str, begin: &Expression) -> Result<Self, String> {
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut chars = source.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                literal.push(ch);
                continue;
            }
            let Some(next) = chars.next() else {
                return Err("trailing boundary escape".into());
            };
            let group = if matches!(next, '1'..='9') {
                let mut digits = next.to_string();
                while let Some(d) = chars.next_if(char::is_ascii_digit) {
                    digits.push(d);
                }
                digits
                    .parse::<usize>()
                    .map_err(|_| "invalid boundary group")?
            } else if next == 'k' && chars.next_if_eq(&'<').is_some() {
                let name: String = chars.by_ref().take_while(|c| *c != '>').collect();
                let mut index = None;
                begin.regex.foreach_name(|key, groups| {
                    if key == name {
                        index = groups.first().copied();
                    }
                    true
                });
                index.ok_or("unknown named boundary group")? as usize
            } else {
                literal.push(ch);
                literal.push(next);
                continue;
            };
            if group > begin.regex.captures_len() {
                return Err("unknown boundary backreference".into());
            }
            parts.push(Part::Literal(std::mem::take(&mut literal)));
            parts.push(Part::Group(group));
        }
        let compiled = if parts.is_empty() {
            Some(Expression::new(source)?)
        } else {
            parts.push(Part::Literal(literal));
            None
        };
        Ok(Self { compiled, parts })
    }

    pub fn resolve(&self, line: &str, hit: &Hit) -> Result<Expression, String> {
        use std::fmt::Write;
        if let Some(compiled) = &self.compiled {
            return Ok(compiled.clone());
        }
        let mut source = String::new();
        for part in &self.parts {
            match part {
                Part::Literal(s) => source.push_str(s),
                Part::Group(i) => {
                    for ch in hit.group(line, *i).unwrap_or_default().chars() {
                        if ch.is_ascii() && !ch.is_ascii_alphanumeric() {
                            write!(source, r"\x{:02x}", ch as u32).unwrap();
                        } else {
                            source.push(ch);
                        }
                    }
                }
            }
            if source.len() > 8192 {
                return Err("expanded boundary too large".into());
            }
        }
        Expression::new(&source)
    }
}

//! TextMate JSON grammar graph. Includes expand to rule IDs at compile time.
//! A begin rule is a terminal in that expansion, so its nested patterns can
//! refer back to an enclosing rule without recursively allocating it.
mod expression;
mod scanner;
#[cfg(test)]
mod tests;

use expression::{Boundary, Expression};
use open_deveco_core::plugin::Language;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_DEPTH: usize = 64;
const MAX_NODES: usize = 1024;
const MAX_CAPTURES: usize = 64;

type Context = usize;

pub(super) struct Grammar {
    contexts: Vec<Vec<usize>>,
    rules: Vec<Rule>,
}

struct Rule {
    expression: Expression,
    scope: String,
    captures: Vec<Capture>,
    block: Option<Block>,
}

struct Block {
    context: Context,
    content: String,
    boundary: Boundary,
    captures: Vec<Capture>,
    continuation: bool,
    end_last: bool,
}

struct Capture {
    group: usize,
    scope: String,
    context: Option<Context>,
}

#[derive(Default)]
struct Node {
    rule: Option<usize>,
    children: Vec<Context>,
}

#[derive(Default)]
struct Compiler<'a> {
    source: Vec<&'a Value>,
    nodes: Vec<Node>,
    rules: Vec<Rule>,
    bytes: usize,
}

fn scope(value: &Value) -> Result<String, String> {
    let name = value.as_str().unwrap_or_default();
    if name.len() > 160 || name.chars().any(char::is_control) {
        return Err("invalid grammar scope".into());
    }
    Ok(name.into())
}

impl<'a> Compiler<'a> {
    fn reserve(&mut self, pattern: &str) -> Result<(), String> {
        self.bytes += pattern.len();
        if pattern.len() > 4096 || pattern.is_empty() || self.bytes > 256 * 1024 {
            return Err("grammar expression size limit exceeded".into());
        }
        Ok(())
    }

    // Register the node before descending. JSON values have stable addresses
    // while this compiler borrows the immutable source tree.
    fn intern(
        &mut self,
        item: &'a Value,
        environment: &[&'a Value],
        depth: usize,
    ) -> Result<Context, String> {
        if let Some(id) = self.source.iter().position(|v| std::ptr::eq(*v, item)) {
            return Ok(id);
        }
        if self.nodes.len() >= MAX_NODES || depth >= MAX_DEPTH {
            return Err("grammar graph limit exceeded".into());
        }
        let id = self.nodes.len();
        self.nodes.push(Node::default());
        self.source.push(item);
        let mut env = environment.to_vec();
        if let Some(repository) = item.get("repository") {
            env.push(repository);
        }
        if item["disabled"].as_bool() == Some(true) || item["disabled"] == 1 {
            return Ok(id);
        }
        if let Some(include) = item["include"].as_str() {
            let target = if matches!(include, "$self" | "$base")
                || self.source[0]["scopeName"].as_str() == Some(include)
            {
                0
            } else {
                let key = include
                    .strip_prefix('#')
                    .ok_or_else(|| format!("unsupported external grammar: {include}"))?;
                let (index, target) = env
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(i, repo)| repo.get(key).map(|v| (i, v)))
                    .ok_or_else(|| format!("unknown grammar include: {include}"))?;
                self.intern(target, &env[..=index], depth + 1)?
            };
            self.nodes[id].children.push(target);
            return Ok(id);
        }
        if let Some(patterns) = item.get("patterns") {
            for pattern in patterns.as_array().ok_or("expected an array of patterns")? {
                let child = self.intern(pattern, &env, depth + 1)?;
                self.nodes[id].children.push(child);
            }
        }
        let begin = item["begin"].as_str();
        if let Some(pattern) = begin.or_else(|| item["match"].as_str()) {
            self.reserve(pattern)?;
            let expression = Expression::new(pattern)?;
            let captures = self.captures(
                if begin.is_some() {
                    item.get("beginCaptures").unwrap_or(&item["captures"])
                } else {
                    &item["captures"]
                },
                &env,
                depth,
            )?;
            let block = if begin.is_some() {
                let continuation = item.get("while").is_some();
                let (field, groups) = if continuation {
                    ("while", "whileCaptures")
                } else {
                    ("end", "endCaptures")
                };
                let delimiter = item[field]
                    .as_str()
                    .ok_or("expected an end or while expression")?;
                self.reserve(delimiter)?;
                Some(Block {
                    context: id,
                    content: scope(&item["contentName"])?,
                    boundary: Boundary::compile(delimiter, &expression)?,
                    captures: self.captures(
                        item.get(groups).unwrap_or(&item["captures"]),
                        &env,
                        depth,
                    )?,
                    continuation,
                    end_last: item["applyEndPatternLast"] == true
                        || item["applyEndPatternLast"] == 1,
                })
            } else {
                None
            };
            self.nodes[id].rule = Some(self.rules.len());
            self.rules.push(Rule {
                expression,
                scope: scope(&item["name"])?,
                captures,
                block,
            });
        } else if !item["patterns"].is_array() {
            return Err("expected a grammar rule".into());
        }
        Ok(id)
    }

    fn captures(
        &mut self,
        value: &'a Value,
        env: &[&'a Value],
        depth: usize,
    ) -> Result<Vec<Capture>, String> {
        let mut output = Vec::new();
        if value.is_null() {
            return Ok(output);
        }
        for (key, item) in value.as_object().ok_or("expected a capture map")? {
            let group = key.parse::<usize>().map_err(|_| "invalid capture number")?;
            if group > MAX_CAPTURES || output.len() > MAX_CAPTURES {
                return Err("capture limit exceeded".into());
            }
            let context = if item.get("patterns").is_some() {
                Some(self.intern(item, env, depth + 1)?)
            } else {
                None
            };
            output.push(Capture {
                group,
                scope: scope(&item["name"])?,
                context,
            });
        }
        Ok(output)
    }

    fn finish(self) -> Result<Grammar, String> {
        let mut contexts = Vec::with_capacity(self.nodes.len());
        let mut edges = 0;
        for node in &self.nodes {
            let mut pending: Vec<_> = node.children.iter().rev().copied().collect();
            let mut seen = BTreeSet::new();
            let mut rules = Vec::new();
            while let Some(i) = pending.pop() {
                if !seen.insert(i) {
                    continue;
                }
                edges += 1;
                if edges > 65536 {
                    return Err("expanded grammar too large".into());
                }
                let child = &self.nodes[i];
                if let Some(rule) = child.rule {
                    rules.push(rule);
                } else {
                    pending.extend(child.children.iter().rev().copied());
                }
            }
            contexts.push(rules);
        }
        if contexts[0].is_empty() {
            return Err("empty or cyclic grammar".into());
        }
        Ok(Grammar {
            contexts,
            rules: self.rules,
        })
    }
}

impl Grammar {
    pub(super) fn scan(
        &self,
        text: &str,
    ) -> Result<Vec<open_deveco_core::PluginHighlight>, String> {
        scanner::scan(self, text)
    }

    pub(super) fn compile(language: &Language) -> Result<Self, String> {
        let mut source = if language.grammar_source.is_empty() {
            json!({"patterns":[]})
        } else {
            serde_json::from_str(&language.grammar_source).map_err(|e| e.to_string())?
        };
        source
            .get_mut("patterns")
            .and_then(Value::as_array_mut)
            .ok_or("expected grammar patterns")?
            .extend(
                language
                    .patterns
                    .iter()
                    .map(|(name, pattern)| json!({"name":name,"match":pattern})),
            );
        let mut compiler = Compiler::default();
        compiler.intern(&source, &[], 0)?;
        compiler.finish()
    }
}

//! Companion-file navigation and completion for Lite Wearable and FA pages.
mod format;
mod hover;
mod links;
#[cfg(test)]
mod offline_tests;
mod syntax;
pub(crate) use format::format;
use std::ops::Range;
use std::path::Path;
pub(crate) use syntax::diagnostics;

use open_deveco_core::{CompletionItem, CompletionKind, LanguageId, LocationLink, TextPosition};
use oxc_allocator::Allocator;
use oxc_ast::{AstKind, ast::Expression};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::GetSpan;

use crate::manager::LspManager;
use crate::text::{offset_at, range_of};

const TAGS: &str = "div text span image list list-item swiper stack input button label switch slider \
    progress picker picker-view canvas chart video tabs tab-bar tab-content textarea scroll marquee \
    option select dialog toggle rating refresh richtext search grid-container grid-row grid-col";
const ATTRIBUTES: &str = "id class style for if elif else show ref value type src disabled checked \
    placeholder name index focusable onclick onchange onlongpress ontouchstart ontouchmove ontouchend \
    onswipe onfocus onblur onkey onscroll onappear ondisappear";
const PROPERTIES: &str = "width height min-width min-height max-width max-height display visibility \
    position left top right bottom flex flex-grow flex-shrink flex-basis flex-direction flex-wrap \
    align-items align-content align-self justify-content margin margin-left margin-top margin-right \
    margin-bottom padding padding-left padding-top padding-right padding-bottom color background-color \
    background-image background-size border border-width border-radius border-color border-style \
    font-size font-weight font-style font-family text-align text-overflow letter-spacing line-height \
    max-lines opacity overflow transform transform-origin transition animation animation-name \
    animation-duration grid-template-columns grid-template-rows grid-gap object-fit";
const MEDIA: &str = "width min-width max-width height min-height max-height aspect-ratio \
    min-aspect-ratio max-aspect-ratio orientation device-type round dark-mode resolution";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Tags,
    Attributes,
    Event,
    Binding,
    Class,
    Id,
    Property,
    Media,
    AtRule,
    Other,
}

fn context(before: &str, language: LanguageId) -> Context {
    if language == LanguageId::Css {
        let tail = before
            .rsplit(['{', '}', ';'])
            .next()
            .unwrap_or("")
            .trim_start();
        if tail.starts_with("@media") && tail.len() > 6 {
            return Context::Media;
        }
        if tail.starts_with('@') {
            return Context::AtRule;
        }
        return if tail.contains(':') {
            Context::Other
        } else {
            Context::Property
        };
    }
    if before
        .rsplit_once("{{")
        .is_some_and(|(_, tail)| !tail.contains("}}"))
    {
        return Context::Binding;
    }
    let Some((_, tag)) = before
        .rsplit_once('<')
        .filter(|(_, tag)| !tag.contains('>'))
    else {
        return Context::Other;
    };
    if !tag.contains(char::is_whitespace) {
        return Context::Tags;
    }
    if let Some((head, value)) = tag.rsplit_once('=')
        && let Some(quote @ ('"' | '\'')) = value.trim_start().chars().next()
        && !value.trim_start()[1..].contains(quote)
    {
        return match head.split_whitespace().last() {
            Some("class") => Context::Class,
            Some("id") => Context::Id,
            Some(name) if name.starts_with("on") => Context::Event,
            _ => Context::Other,
        };
    }
    Context::Attributes
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '$')
}

// Oxc skips occurrences in comments and strings, and accepts both JS object
// methods and named declarations in a TypeScript companion.
fn script_symbols(path: &Path, text: &str, events_only: bool) -> Vec<Range<usize>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(
        &allocator,
        text,
        crate::oxc_engine::source_type(path, LanguageId::TypeScript),
    )
    .parse();
    let model = SemanticBuilder::new()
        .with_build_nodes(true)
        .build(&parsed.program);
    model
        .semantic
        .nodes()
        .iter()
        .filter_map(|node| {
            let span = match node.kind() {
                AstKind::ObjectProperty(p)
                    if !p.computed
                        && (!events_only
                            || matches!(
                                p.value,
                                Expression::FunctionExpression(_)
                                    | Expression::ArrowFunctionExpression(_)
                            )) =>
                {
                    p.key.span()
                }
                AstKind::MethodDefinition(m) if !m.computed => m.key.span(),
                AstKind::Function(f) => f.id.as_ref()?.span,
                AstKind::VariableDeclarator(d)
                    if !events_only
                        || matches!(
                            d.init,
                            Some(
                                Expression::FunctionExpression(_)
                                    | Expression::ArrowFunctionExpression(_)
                            )
                        ) =>
                {
                    d.id.get_binding_identifier()?.span
                }
                _ => return None,
            };
            let mut range = span.start as usize..span.end as usize;
            let value = text.get(range.clone())?;
            if value.starts_with(['"', '\'']) && value.len() >= 2 {
                range.start += 1;
                range.end -= 1;
            }
            (!range.is_empty() && text[range.clone()].chars().all(word_char)).then_some(range)
        })
        .collect()
}

// Walk only structural selector/attribute nodes, avoiding CSS comments,
// declarations, HML text and attributes with the same spelling.
fn selectors(text: &str, snapshot: &syntax::Syntax, css: bool, class: bool) -> Vec<Range<usize>> {
    let mut cursor = snapshot.tree.walk();
    let mut matches = vec![];
    loop {
        let node = cursor.node();
        if css
            && node.kind() == if class { "class_name" } else { "id_name" }
            && node
                .parent()
                .is_some_and(|p| matches!(p.kind(), "class_selector" | "id_selector"))
        {
            matches.push(node.byte_range());
        }
        if !css
            && node.kind() == "attribute"
            && let Some(name) = node.named_child(0)
            && &text[name.byte_range()] == if class { "class" } else { "id" }
            && let Some(value) = node.named_child(1)
        {
            let raw = &text[value.byte_range()];
            let mut offset = value.start_byte();
            for part in raw.split_inclusive(char::is_whitespace) {
                let word = part.trim_end().trim_matches(['"', '\'']);
                if !word.is_empty() && word.chars().all(word_char) {
                    let start = offset + usize::from(part.starts_with(['"', '\'']));
                    matches.push(start..start + word.len());
                }
                offset += part.len();
            }
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return matches;
            }
        }
    }
}

impl LspManager {
    fn companions(
        &self,
        path: &Path,
        context: Context,
        mut accept: impl FnMut(&Path, &str, Range<usize>) -> bool,
    ) {
        let extensions: &[&str] = match context {
            Context::Event | Context::Binding => &["js", "ts"],
            Context::Class | Context::Id => {
                return self.visit_styles(path, context == Context::Class, accept);
            }
            _ => return,
        };
        for ext in extensions {
            let sibling = path.with_extension(ext);
            let Some(text) = self.companion(&sibling) else {
                continue;
            };
            let ranges = script_symbols(&sibling, &text, context == Context::Event);
            if ranges
                .into_iter()
                .any(|range| accept(&sibling, &text, range))
            {
                return;
            }
        }
    }

    pub(super) fn lite_completion(
        &self,
        path: &Path,
        language: LanguageId,
        text: &str,
        pos: TextPosition,
    ) -> Vec<CompletionItem> {
        let end = offset_at(text, pos);
        let start = text[..end].trim_end_matches(word_char).len();
        let prefix = &text[start..end];
        let ctx = context(&text[..end], language);
        let (words, kind) = match ctx {
            Context::Tags => (TAGS, CompletionKind::Class),
            Context::Attributes => (ATTRIBUTES, CompletionKind::Property),
            Context::Media => (MEDIA, CompletionKind::Property),
            Context::Property => (PROPERTIES, CompletionKind::Property),
            Context::AtRule => ("media keyframes import", CompletionKind::Keyword),
            Context::Event => ("", CompletionKind::Method),
            Context::Class | Context::Id => ("", CompletionKind::Class),
            Context::Binding => ("", CompletionKind::Variable),
            Context::Other => return vec![],
        };
        let mut candidates = std::collections::BTreeSet::<String>::new();
        candidates.extend(
            words
                .split_whitespace()
                .filter(|v| v.starts_with(prefix))
                .map(String::from),
        );
        self.companions(path, ctx, |_, source, range| {
            let name = &source[range];
            if name.starts_with(prefix) {
                candidates.insert(name.to_string());
            }
            false
        });
        let range = Some(range_of(text, &(start..end)));
        candidates
            .into_iter()
            .map(|label| CompletionItem {
                additional_text_edits: Vec::new(),
                resolve_id: None,
                label,
                kind,
                range,
                detail: None,
                documentation: None,
                insert_text: None,
                filter_text: None,
                sort_text: None,
            })
            .collect()
    }

    pub(super) fn lite_definition(
        &self,
        path: &Path,
        language: LanguageId,
        text: &str,
        pos: TextPosition,
    ) -> Option<LocationLink> {
        let offset = offset_at(text, pos);
        let snapshot = syntax::parse(language, text).ok()?;
        let node = syntax::at(snapshot.tree.root_node(), offset)?;
        if node.kind() == "comment" {
            return None;
        }
        if let Some(link) = self.lite_import(path, language, text, offset, &snapshot) {
            return Some(link);
        }
        let start = text[..offset].trim_end_matches(word_char).len();
        let end = text.len() - text[offset..].trim_start_matches(word_char).len();
        let name = text.get(start..end).filter(|s| !s.is_empty())?;
        if language == LanguageId::Css {
            let class = match node.kind() {
                "class_name" if node.parent()?.kind() == "class_selector" => true,
                "id_name" => false,
                _ => return None,
            };
            let file = path.with_extension("hml");
            let source = self.companion(&file)?;
            let markup = syntax::parse(LanguageId::Hml, &source).ok()?;
            let span = selectors(&source, &markup, false, class)
                .into_iter()
                .find(|r| &source[r.clone()] == name)?;
            return Some(LocationLink {
                file,
                range: range_of(&source, &span),
            });
        }
        if node.kind() != "attribute_value"
            && !snapshot.bindings.iter().any(|span| span.contains(&start))
        {
            return None;
        }
        let mut result = None;
        self.companions(
            path,
            context(&text[..start], language),
            |sibling, source, span| {
                if &source[span.clone()] != name {
                    return false;
                }
                result = Some(LocationLink {
                    file: sibling.into(),
                    range: range_of(source, &span),
                });
                true
            },
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::position_at;
    use open_deveco_core::LspService;

    #[test]
    fn hml_and_responsive_css_offer_contextual_replacements() {
        let manager = LspManager::new();
        for (file, typed, expected, prefix) in [
            ("page.hml", "<sw", "swiper", "sw"),
            ("page.hml", "<text onc", "onclick", "onc"),
            ("page.css", "@med", "media", "med"),
            ("page.css", "@media (max-w", "max-width", "max-w"),
            ("page.css", ".page { flex-d", "flex-direction", "flex-d"),
        ] {
            let items = manager
                .complete(Path::new(file), typed, position_at(typed, typed.len()))
                .unwrap();
            let item = items
                .iter()
                .find(|i| i.label == expected)
                .unwrap_or_else(|| panic!("{typed}: {items:?}"));
            assert_eq!(
                item.range,
                Some(range_of(typed, &(typed.len() - prefix.len()..typed.len())))
            );
        }
    }

    #[test]
    fn event_and_binding_navigation_prefer_live_script_declarations() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("page.hml");
        let manager = LspManager::new();
        let js = file.with_extension("js");
        std::fs::write(&js, "export default {old(){}}").unwrap();
        let script = "// tap is not the target\nexport default {data: {title:'🌏'}, tap(){}}";
        manager
            .open_document(&js, LanguageId::TypeScript, script)
            .unwrap();
        let ts = file.with_extension("ts");
        std::fs::write(&ts, "export function next():void {}").unwrap();
        let text = r#"<text onclick="tap">{{title}}</text><button onclick="next"/>"#;
        for word in ["tap", "title", "next"] {
            let cursor = position_at(text, text.find(word).unwrap() + 1);
            let items = manager.complete(&file, text, cursor).unwrap();
            assert!(items.iter().any(|i| i.label == word), "{items:?}");
            let link = manager
                .goto_definition(&file, text, cursor)
                .unwrap()
                .unwrap();
            if word == "next" {
                assert_eq!(link.file, ts);
            } else {
                assert_eq!(link.file, js);
                assert_eq!(
                    link.range.start,
                    position_at(script, script.rfind(word).unwrap())
                );
            }
        }
        let plain = "<text>tap</text>";
        assert!(
            manager
                .goto_definition(&file, plain, position_at(plain, 7))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn selector_links_are_bidirectional_and_ignore_comments() {
        let file = Path::new("card.hml");
        let css = file.with_extension("css");
        let manager = LspManager::new();
        let markup = r#"<text class="card large" id="main"/>"#;
        let style = "/* .large #main */\n.large, #main { width: 10px; }";
        manager
            .open_document(file, LanguageId::Hml, markup)
            .unwrap();
        manager.open_document(&css, LanguageId::Css, style).unwrap();
        for word in ["large", "main"] {
            let source = position_at(markup, markup.find(word).unwrap());
            let target = position_at(style, style.rfind(word).unwrap());
            let link = manager
                .goto_definition(file, markup, source)
                .unwrap()
                .unwrap();
            assert_eq!(link.file, css);
            assert_eq!(link.range.start, target);
            let back = manager
                .goto_definition(&css, style, target)
                .unwrap()
                .unwrap();
            assert_eq!(back.file, file);
            assert_eq!(back.range.start, source);
        }
    }
}

//! Local documentation is selected by syntax node, never by text search
//! through comments or quoted CSS content.
use super::*;
use open_deveco_core::HoverInfo;

fn known(words: &str, name: &str) -> bool {
    words.split_whitespace().any(|v| v == name)
}

fn docs(kind: &str, name: &str) -> Option<String> {
    let description = match kind {
        "tag_name" if known(TAGS, name) || name == "element" => match name {
            "div" => {
                "HML container. Use flex-direction, align-items and justify-content to arrange its children."
            }
            "text" | "span" => "HML text. Place {{expression}} in its content to show bound data.",
            "image" => "HML image. Set src to its resource path and object-fit to control scaling.",
            "list" => "HML scrolling list of list-item children.",
            "list-item" => {
                "HML item inside a list. Use for to repeat items from a data collection."
            }
            "input" | "textarea" => "HML text entry. Bind value and handle onchange.",
            "element" => {
                "HML custom component import. Set name and the relative src of its HML file."
            }
            "button" => "HML button. Attach onclick to a page method.",
            _ => "HML component. Use class or id to apply styles from the page stylesheet.",
        },
        "attribute_name" if known(ATTRIBUTES, name) => match name {
            "class" => "Space-separated stylesheet classes. A class selector starts with a dot.",
            "id" => "Unique HML element identifier. An ID selector starts with #.",
            "if" | "elif" | "else" => {
                "Conditional rendering. Only the matching branch creates its elements."
            }
            "show" => "Boolean binding controlling visibility without removing the element.",
            "for" => "Repeat this element for each item in a bound collection.",
            "src" => "Path to the component or resource.",
            "style" => "Inline CSS declarations for this element.",
            event if event.starts_with("on") => {
                "HML event handler. Specify a method from the companion script."
            }
            _ => "HML component attribute. A value may reference data with {{expression}}.",
        },
        "property_name" if known(PROPERTIES, name) => match name {
            "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
                "CSS size of the element. Specify a length or percentage."
            }
            "display" => {
                "CSS layout mode. Use flex for a flexible container or none to hide the element."
            }
            "color" => "CSS text color. Example: #3478e5.",
            "background-color" => "CSS fill color behind the element content.",
            "margin" => "CSS outer spacing. Four lengths apply to top, right, bottom and left.",
            "padding" => "CSS spacing between the content and its border.",
            "flex-direction" => {
                "Direction of the flex main axis: row, row-reverse, column or column-reverse."
            }
            "justify-content" => "Distributes flex children along the main axis.",
            "align-items" => "Aligns flex children along the cross axis.",
            "font-size" => "CSS font size. Specify a length.",
            "opacity" => "CSS opacity from 0 (transparent) to 1 (opaque).",
            _ => "CSS property of the selected HML elements.",
        },
        "property_name" if name.starts_with("--") => {
            "CSS custom property. Read its value with var()."
        }
        "class_name" => "CSS class selector. Matches a name in the HML class attribute.",
        "id_name" => "CSS ID selector. Matches the HML id attribute.",
        "@media" => "CSS conditional rules for devices or viewports matching a media query.",
        "@import" => "CSS stylesheet import. Navigate to a local file using Go to Definition.",
        "feature_name" if known(MEDIA, name) => {
            "CSS media feature used to select a responsive layout."
        }
        _ => return None,
    };
    Some(format!("{name} — {description}"))
}

impl LspManager {
    pub(crate) fn lite_hover(
        &self,
        path: &Path,
        kind: LanguageId,
        text: &str,
        pos: TextPosition,
    ) -> Option<HoverInfo> {
        let offset = offset_at(text, pos);
        let snapshot = syntax::parse(kind, text).ok()?;
        let node = syntax::at(snapshot.tree.root_node(), offset)?;
        if node.kind() == "comment" {
            return None;
        }
        let hover = |contents: String, span: Range<usize>| {
            Some(HoverInfo {
                contents,
                range: Some(range_of(text, &span)),
            })
        };
        if let Some(contents) = docs(node.kind(), &text[node.byte_range()]) {
            return hover(contents, node.byte_range());
        }
        if let Some(link) = self.lite_import(path, kind, text, offset, &snapshot) {
            let root = self.workspace_root_snapshot();
            let file = root
                .as_deref()
                .and_then(|r| link.file.strip_prefix(r).ok())
                .unwrap_or(&link.file);
            return hover(
                format!(
                    "{} · {}",
                    if kind == LanguageId::Hml {
                        "HML"
                    } else {
                        "CSS"
                    },
                    file.display()
                ),
                node.byte_range(),
            );
        }
        if kind != LanguageId::Hml {
            return None;
        }
        let start = text[..offset].trim_end_matches(word_char).len();
        let end = text.len() - text[offset..].trim_start_matches(word_char).len();
        if start >= end {
            return None;
        }
        let word = &text[start..end];
        let label = if snapshot.bindings.iter().any(|span| span.contains(&start)) {
            "HML binding"
        } else if node.kind() == "attribute_value" {
            match context(&text[..start], kind) {
                Context::Class => "CSS class",
                Context::Id => "CSS ID",
                Context::Event => "HML event handler",
                _ => return None,
            }
        } else {
            return None;
        };
        let mut contents = format!("{word} — {label}");
        if let Some(link) = self.lite_definition(path, kind, text, pos)
            && let Some(name) = link.file.file_name()
        {
            contents.push_str(&format!(
                " · {}:{}",
                name.to_string_lossy(),
                link.range.start.line + 1
            ));
        }
        hover(contents, start..end)
    }
}

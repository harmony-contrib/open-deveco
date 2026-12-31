use super::*;
use crate::editor::CodeViewTypography;
use crate::{highlighter, plugins};

const METRICS: &[(&str, &str)] = &[
    ("editor-foreground", "customization.foreground"),
    ("editor-background", "customization.background"),
    ("editor-muted-foreground", "customization.line_numbers"),
    ("editor-sidebar-primary", "customization.selection"),
];
const TOKENS: &[(&str, &str)] = &[
    ("keyword", "customization.keyword"),
    ("attribute", "customization.attribute"),
    ("comment", "customization.comment"),
    ("type", "customization.type"),
    ("title", "customization.function"),
    ("number", "customization.number"),
    ("string", "customization.string"),
];

#[derive(Clone, Copy)]
struct Selection {
    language: Signal<&'static str>,
    role: Signal<&'static str>,
}
impl Selection {
    fn active(self, t: &EditorTint) -> bool {
        t.language == self.language.get() && t.role == self.role.get()
    }
    fn custom(self) -> Option<EditorTint> {
        draft(|c| c.colors.iter().find(|t| self.active(t)).cloned())
    }
    fn current(self) -> EditorTint {
        self.custom().unwrap_or_else(|| {
            let language = self.language.get();
            let role = self.role.get();
            let key = if language.is_empty() {
                role.to_owned()
            } else {
                format!("syntax-{role}")
            };
            EditorTint {
                language: language.into(),
                role: role.into(),
                color: color(highlighter::inherited_color(&key)).to_hex(),
                background: String::new(),
                stripe: String::new(),
                bold: false,
                italic: false,
                underline: false,
            }
        })
    }
    fn change(self, update: impl FnOnce(&mut EditorTint)) {
        let mut item = self.current();
        update(&mut item);
        edit(|p| {
            if let Some(active) = p.colors.iter_mut().find(|t| self.active(t)) {
                *active = item;
            } else {
                p.colors.push(item);
            }
        });
    }
    fn reset(self) {
        edit(|p| p.colors.retain(|t| !self.active(t)));
    }
}
fn sample(lang: &str) -> &'static str {
    match lang {
        "cpp" => {
            "// Geometry\nstruct Point { int x; int y; };\nint main() {\n    Point p = { 42, 7 };\n    return p.x;\n}"
        }
        "c" => {
            "// Geometry\nstruct Point { int x; int y; };\nint main(void) {\n    struct Point p = { 42, 7 };\n    return p.x;\n}"
        }
        "idl" | "taihe" => "// Geometry\ninterface Point {\n  int move(in int x, in int y);\n}",
        "javascript" | "jsx" => {
            "// Geometry\nclass Point {\n  x = 42;\n  label() { return 'Point'; }\n}"
        }
        "typescript" | "tsx" => {
            "// Geometry\ninterface Point { x: number; y: number; }\nconst origin: Point = { x: 42, y: 7 };"
        }
        "go" => "package main\n\n// Geometry\ntype Point struct { X, Y int }\nvar p = Point{42, 7}",
        "java" => {
            "// Geometry\nclass Point {\n    private int x = 42;\n    String label() { return \"Point\"; }\n}"
        }
        "cangjie" => "package demo\n\n// Geometry\nmain() {\n    let x = 42\n    println(x)\n}",
        "cmake" => {
            "# Example\ncmake_minimum_required(VERSION 3.20)\nproject(Geometry)\nadd_executable(point main.cpp)"
        }
        "bash" => "#!/bin/bash\n# Example\nname='Point'\nx=42\necho \"$name: $x\"",
        "yaml" => "# Geometry\npoint:\n  name: 'Point'\n  x: 42\n  y: 7",
        "toml" => "# Geometry\n[point]\nname = 'Point'\nx = 42\ny = 7",
        "markdown" => {
            "# Geometry\n\nA **point** has two coordinates.\n\n- First axis\n- Second axis"
        }
        "rust" => {
            "// Geometry\nstruct Point { x: i32, y: i32 }\nfn main() {\n    let point = Point { x: 42, y: 7 };\n    println!(\"{}\", point.x);\n}"
        }
        "json" | "json5" => {
            "{\n  \"name\": \"Harmony\",\n  \"version\": 42,\n  \"enabled\": true\n}"
        }
        "hml" | "html" => "<!-- Demo -->\n<div class=\"panel\">\n  <text>Hello</text>\n</div>",
        "css" => ".panel {\n  color: #1487ee;\n  width: 42px;\n}",
        "python" => {
            "# Geometry\nclass Point:\n    x = 42\n    def label(self):\n        return 'Point'"
        }
        "arkts" | "" => {
            "// ArkUI\n@Component\nstruct Demo {\n  @State count: number = 42\n  build() {\n    Text('Hello').fontSize(this.count)\n  }\n}"
        }
        _ => "Point(42, 7)",
    }
}
fn surface(role: &str) -> AdaptiveColor {
    draft(|c| {
        c.colors
            .iter()
            .find(|t| t.language.is_empty() && t.role == role)
            .and_then(|t| Hsla::parse_hex(&t.color).ok())
    })
    .map(|c| AdaptiveColor::new(c, c))
    .unwrap_or_else(|| highlighter::inherited_color(role))
}
fn preview_classes() -> nsh_base::editor::EditorClasses {
    let mut classes = crate::theme::editor_classes();
    let ink = |role| color(surface(role)).to_hex();
    let foreground = |role| Some(SharedString::from(format!("text-[{}]", ink(role))));
    let bg = |role| Some(SharedString::from(format!("bg-[{}]", ink(role))));
    classes.line = foreground("editor-foreground");
    classes.gutter = bg("editor-background");
    classes.line_number = foreground("editor-muted-foreground");
    classes.active_line_number = foreground("editor-foreground");
    classes.fold_marker = foreground("editor-muted-foreground");
    classes.selection = bg("editor-sidebar-primary");
    classes
}

fn preview(id: Signal<&'static str>) -> impl IntoElement {
    dynamic(move || {
        let lang = match id.get() {
            "" => "arkts",
            name => name,
        };
        let source = sample(lang);
        let spans = signal(Vec::new());
        let issue = signal(None::<String>);
        let syntax = app_services().syntax;
        spawn(async move {
            match blocking(move || syntax.highlight(lang, source)).await {
                Ok(Ok(tokens)) => spans.set(tokens),
                Ok(Err(e)) => issue.set(Some(e.to_string())),
                Err(e) => issue.set(Some(e.to_string())),
            }
        });
        column().child(error(move || issue.get())).child(
            nsh_base::editor()
                .test_id("scheme-preview")
                .w_full()
                .h(px(180.))
                .read_only(true)
                .classes(preview_classes)
                .bg(|| surface("editor-background"))
                .text_color(|| surface("editor-foreground"))
                .value(move || Some(SharedString::from(source)))
                .language(move || Some(SharedString::from(lang)))
                .fixed_code_typography(13., 20.)
                .decorations(move || {
                    draft(|p| {
                        highlighter::preview_styles(lang, source, spans.get(), &p.colors)
                            .into_iter()
                            .map(|(range, style)| plugins::syntax_decoration(range, style))
                            .collect::<Vec<_>>()
                    })
                }),
        )
    })
}

pub(super) fn page() -> impl IntoElement {
    let pages = use_context::<super::super::PageSelection>().unwrap_or_default();
    let selection = Selection {
        language: pages.palette,
        role: pages.role,
    };
    let lang = selection.language;
    let list = dynamic(move || {
        let slots = if lang.get().is_empty() {
            METRICS
        } else {
            TOKENS
        };
        column().children(slots.iter().map(move |&(role, key)| {
            item(
                format!("color-role-{role}"),
                move || nsh_core::t!(key),
                move || selection.role.get() == role,
                move || selection.role.set(role),
            )
        }))
    });
    column()
        .child(
            row()
                .child(text(tr("appearance.scheme")).text_size(px(13.)))
                .child(crate::theme::editor_scheme(true))
                .child(secondary_button(
                    tr("customization.change_theme"),
                    store::open_preferences,
                )),
        )
        .child(choices(
            "customization.language",
            std::iter::once("").chain(languages()),
            language,
            move || lang.get(),
            move |v| {
                selection.role.set(if v.is_empty() {
                    "editor-foreground"
                } else {
                    "keyword"
                });
                lang.set(v);
            },
        ))
        .child(
            row()
                .child(view().w(px(165.)).child(table(list, 240.)))
                .child(
                    column()
                        .flex_1()
                        .min_w(px(210.))
                        .child(option_checkbox(
                            "customization.inherit",
                            move || selection.custom().is_none(),
                            move |inherit| {
                                if inherit {
                                    selection.reset()
                                } else {
                                    selection.change(|_| {})
                                }
                            },
                        ))
                        .child(
                            row()
                                .child(
                                    view()
                                        .size(px(24.))
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(|| theme().border)
                                        .bg(move || {
                                            Hsla::parse_hex(&selection.current().color)
                                                .map(|c| AdaptiveColor::new(c, c))
                                                .unwrap_or(AdaptiveColor::TRANSPARENT)
                                        }),
                                )
                                .child(text(tr("customization.foreground")).text_size(px(12.)))
                                .child(
                                    text_field()
                                        .test_id("scheme-color")
                                        .flex_1()
                                        .min_w(px(90.))
                                        .max_length(9)
                                        .value(move || selection.current().color)
                                        .on_change(move |s: &str| {
                                            selection.change(|t| t.color = s.to_string())
                                        }),
                                ),
                        )
                        .child(when(
                            move || !lang.get().is_empty(),
                            move || {
                                column()
                                    .child(field(
                                        "customization.background",
                                        move || selection.current().background,
                                        move |v| selection.change(|t| t.background = v),
                                    ))
                                    .child(field(
                                        "customization.stripe",
                                        move || selection.current().stripe,
                                        move |v| selection.change(|t| t.stripe = v),
                                    ))
                                    .child(
                                        row()
                                            .child(option_checkbox(
                                                "customization.bold",
                                                move || selection.current().bold,
                                                move |v| selection.change(|t| t.bold = v),
                                            ))
                                            .child(option_checkbox(
                                                "customization.italic",
                                                move || selection.current().italic,
                                                move |v| selection.change(|t| t.italic = v),
                                            ))
                                            .child(option_checkbox(
                                                "customization.underline",
                                                move || selection.current().underline,
                                                move |v| selection.change(|t| t.underline = v),
                                            )),
                                    )
                            },
                        ))
                        .child(hint("customization.color_hint"))
                        .child(error(move || {
                            let current = selection.current();
                            (!valid_hex(&current.color)
                                || !valid_bg(&current.background)
                                || !valid_bg(&current.stripe))
                            .then(|| nsh_core::t!("customization.bad_color"))
                        })),
                ),
        )
        .child(
            text(tr("customization.preview"))
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(13.)),
        )
        .child(preview(lang))
}

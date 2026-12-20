//! The log belongs to the current preview, independently of build output.
use super::*;
use regex::Regex;

#[derive(Clone, Copy)]
pub(super) struct Log {
    lines: Signal<Vec<String>>,
    pub visible: Signal<bool>,
}
impl Log {
    pub fn new() -> Self {
        Self {
            lines: signal(Vec::new()),
            visible: signal(false),
        }
    }
    pub fn toggle(self) {
        self.visible.update(|v| *v = !*v)
    }
    pub fn append(self, index: usize, line: String) {
        self.lines.update(|lines| {
            if lines.len() >= 1000 {
                lines.drain(..128);
            }
            lines.push(format!("[{}] {line}", index + 1));
        });
    }
}

fn query(log: Log, term: &str, regex: bool, filter: bool) -> String {
    let matcher = if regex && !term.is_empty() {
        match Regex::new(term) {
            Ok(v) => Some(v),
            Err(e) => return e.to_string(),
        }
    } else {
        None
    };
    let plain = term.to_lowercase();
    log.lines.with(|lines| {
        lines
            .iter()
            .filter(|line| {
                if filter
                    && !(line.contains("JSApp")
                        || line.contains("JSAPP")
                        || line.contains("Console")
                        || line.contains("] at ")
                        || line.contains("Uncaught")
                        || line.contains("Stacktrace")
                        || line.contains("Error")
                        || line.contains("ERROR"))
                {
                    return false;
                }
                matcher.as_ref().map_or_else(
                    || line.to_lowercase().contains(&plain),
                    |re| re.is_match(line),
                )
            })
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    })
}

pub(super) fn footer(log: Log) -> impl IntoElement {
    let term = signal(String::new());
    let regex = signal(false);
    let wrap = signal(true);
    let filter = signal(false);
    let follow = signal(true);
    let output = element_ref();
    view()
        .flex_col()
        .w_full()
        .flex_shrink_0()
        .border_t_1()
        .border_color(|| theme().border)
        .bg(|| theme().sidebar)
        .child(
            view()
                .h(px(30.))
                .w_full()
                .px_1()
                .flex_row()
                .items_center()
                .child(
                    button()
                        .flex_1()
                        .min_w(px(0.))
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .px_1p5()
                        .rounded(px(4.))
                        .h(px(24.))
                        .hover(|s| s.bg(|| theme().accent))
                        .focus_visible(|s| s.outline(px(2.)).outline_color(|| theme().ring))
                        .on_press(move || log.toggle())
                        .child(lucide_icon(
                            move || {
                                if log.visible.get() {
                                    Lucide::ChevronDown
                                } else {
                                    Lucide::ChevronRight
                                }
                            },
                            13.,
                            || color(theme().muted_foreground),
                        ))
                        .child(lucide_icon(Lucide::Terminal, 14., || {
                            color(theme().muted_foreground)
                        }))
                        .child(
                            text(tr("panels.preview_logs"))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(|| theme().foreground),
                        ),
                )
                .child(when(
                    move || log.visible.get(),
                    move || {
                        view()
                            .flex_row()
                            .child(icon_button(
                                Lucide::Funnel,
                                tr("profiles.filter"),
                                move || filter.get(),
                                move || filter.update(|v| *v = !*v),
                            ))
                            .child(icon_button(
                                Lucide::TextWrap,
                                tr("profiles.wrap"),
                                move || wrap.get(),
                                move || wrap.update(|v| *v = !*v),
                            ))
                            .child(icon_button(
                                Lucide::ChevronsDown,
                                tr("profiles.end"),
                                move || follow.get(),
                                move || {
                                    follow.set(true);
                                    output.scroll_to_end(false)
                                },
                            ))
                            .child(icon_button(
                                Lucide::Eraser,
                                tr("profiles.clear"),
                                || false,
                                move || log.lines.set(vec![]),
                            ))
                            .child(icon_button(
                                Lucide::Minus,
                                tr("tab_menu.close"),
                                || false,
                                move || log.toggle(),
                            ))
                    },
                )),
        )
        .child(when(
            move || log.visible.get(),
            move || {
                let result = computed(move || query(log, &term.get(), regex.get(), filter.get()));
                view()
                    .h(px(180.))
                    .w_full()
                    .flex_col()
                    .bg(|| theme().card)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .p_1()
                            .w_full()
                            .child(
                                text_field()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .placeholder(crate::i18n::tr_string("panels.preview_search"))
                                    .value(move || term.get())
                                    .on_change(move |s: &str| term.set(s.to_string())),
                            )
                            .child(crate::controls::option_checkbox(
                                "profiles.regex",
                                move || regex.get(),
                                move |v| regex.set(v),
                            )),
                    )
                    .child(
                        scroll()
                            .w_full()
                            .min_h(px(0.))
                            .flex_1()
                            .element_ref(&output)
                            .on_scroll(move |e: &nsh_core::element::ScrollEvent| {
                                follow.set(
                                    e.offset.y + e.size.height + px(4.) >= e.content_size.height,
                                )
                            })
                            .child(
                                view()
                                    .w_full()
                                    .px_2()
                                    .on_layout(move |_: &Bounds<Points>| {
                                        if follow.get_untracked() {
                                            output.scroll_to_end(false)
                                        }
                                    })
                                    .child(dynamic(move || {
                                        let body = text(move || result.get())
                                            .text_size(px(11.))
                                            .text_color(|| theme().foreground);
                                        if wrap.get() {
                                            body.w_full().into_element()
                                        } else {
                                            scroll()
                                                .horizontal()
                                                .w_full()
                                                .child(body.flex_shrink_0())
                                                .into_element()
                                        }
                                    })),
                            ),
                    )
            },
        ))
}

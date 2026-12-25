//! The symbol editor changes the outer draft only when the user confirms it.
use super::*;
use crate::controls::{icon_menu, popup_key, popup_selection, viewport};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Ark,
    Cpp,
    Instruction,
}

impl Kind {
    fn title(self) -> &'static str {
        match self {
            Self::Ark => "breakpoint_policy.ark_title",
            Self::Cpp => "breakpoint_policy.cpp_title",
            Self::Instruction => "breakpoint_policy.instruction_title",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Ark => "breakpoint_policy.method",
            Self::Cpp => "breakpoint_policy.symbol",
            Self::Instruction => "breakpoint_policy.address",
        }
    }
}

#[derive(Clone)]
pub(super) struct Entry {
    kind: Kind,
    index: Option<usize>,
    name: String,
    module: String,
}

impl Entry {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            index: None,
            name: String::new(),
            module: String::new(),
        }
    }

    fn existing(i: usize, p: &Point) -> Option<Self> {
        let (kind, name, module) = match &p.target {
            Target::Source => return None,
            Target::ArkSymbol { method } => (Kind::Ark, method, None),
            Target::CppSymbol { symbol, module } => (Kind::Cpp, symbol, module.clone()),
            Target::Instruction { address } => (Kind::Instruction, address, None),
        };
        Some(Self {
            kind,
            index: Some(i),
            name: name.clone(),
            module: module.unwrap_or_default(),
        })
    }

    fn target(&self, points: &[Point]) -> Result<Target, &'static str> {
        let name = self.name.trim();
        if name.is_empty()
            || self.name.chars().any(char::is_control)
            || self.module.chars().any(char::is_control)
        {
            return Err("breakpoint_policy.required");
        }
        let target = match self.kind {
            Kind::Ark => Target::ArkSymbol {
                method: name.to_owned(),
            },
            Kind::Cpp => {
                let module = self.module.trim();
                Target::CppSymbol {
                    symbol: name.to_owned(),
                    module: (!module.is_empty()).then(|| module.to_owned()),
                }
            }
            Kind::Instruction => {
                let digits = name
                    .strip_prefix("0x")
                    .or_else(|| name.strip_prefix("0X"))
                    .unwrap_or(name);
                let address = u64::from_str_radix(digits, 16)
                    .ok()
                    .filter(|&v| v != 0 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("breakpoint_policy.invalid_address")?;
                Target::Instruction {
                    address: format!("0x{address:x}"),
                }
            }
        };
        if points
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != self.index && p.target == target)
        {
            return Err("breakpoint_policy.duplicate");
        }
        Ok(target)
    }
}

impl Draft {
    fn accept_entry(&mut self) {
        let Some(entry) = &self.child else { return };
        let Ok(target) = entry.target(&self.points) else {
            return;
        };
        if let Some(i) = entry.index {
            let Some(point) = self.points.get_mut(i) else {
                return;
            };
            if point.target != target {
                point.target = target;
                point.verified = false;
            }
            self.select(i);
        } else {
            self.insert(Point {
                target,
                line: 0,
                ..Default::default()
            });
        }
        self.child = None;
    }
}

fn begin(kind: Kind) {
    draft().update(|s| s.child = Some(Entry::new(kind)));
}
pub(super) fn edit(i: usize) {
    draft().update(|s| s.child = s.points.get(i).and_then(|p| Entry::existing(i, p)));
}
pub(super) fn cancel() {
    draft().update(|s| s.child = None);
}
pub(super) fn is_open() -> bool {
    draft().with(|s| s.child.is_some())
}
fn accept() {
    draft().update(Draft::accept_entry);
}
fn error() -> Option<&'static str> {
    draft().with(|s| s.child.as_ref()?.target(&s.points).err())
}

pub(super) fn add_menu() -> impl IntoElement {
    let shown = signal(false);
    let anchor = element_ref();
    view()
        .child(
            icon_button(
                Lucide::Plus,
                tr("breakpoint_policy.add"),
                move || shown.get(),
                move || shown.update(|v| *v = !*v),
            )
            .test_id("breakpoint_policy.add")
            .element_ref(&anchor),
        )
        .child(when(
            move || shown.get(),
            move || {
                let selected = popup_selection(|| 2);
                let choose = move |i| {
                    shown.set(false);
                    begin(if i == 0 { Kind::Ark } else { Kind::Cpp });
                };
                popup_key("enter", move || choose(selected.get_untracked()));
                let focus = element_ref();
                nsh_core::element::after_render(move || focus.focus());
                let mut items = view()
                    .element_ref(&focus)
                    .focusable(true)
                    .w(px(288.))
                    .p(px(3.))
                    .flex_col()
                    .rounded_md()
                    .shadow_md()
                    .bg(|| theme().popover)
                    .border_1()
                    .border_color(|| theme().border);
                for (i, label) in ["breakpoint_policy.ark", "breakpoint_policy.cpp"]
                    .into_iter()
                    .enumerate()
                {
                    popup_key(&(i + 1).to_string(), move || choose(i));
                    items = items.child(
                        view()
                            .test_id(label)
                            .w_full()
                            .h(px(24.))
                            .px_2()
                            .gap_2()
                            .flex_row()
                            .items_center()
                            .rounded(px(4.))
                            .cursor_pointer()
                            .style_when(move || selected.get() == i, |s| s.bg(|| theme().accent))
                            .on_mouse_enter(move |_: &MouseEvent| selected.set(i))
                            .on_press(move || choose(i))
                            .child(
                                text((i + 1).to_string())
                                    .text_size(px(12.))
                                    .text_color(|| theme().muted_foreground),
                            )
                            .child(lucide_icon(Lucide::Diamond, 14., || {
                                color(theme().destructive)
                            }))
                            .child(text(tr(label)).truncate().text_size(px(13.))),
                    );
                }
                overlay()
                    .anchor(&anchor)
                    .placement(Placement::Bottom)
                    .align(Align::Start)
                    .on_press_outside(move |_: &nsh_core::Point<Points>| shown.set(false))
                    .on_cancel(move || {
                        shown.set(false);
                        anchor.focus();
                    })
                    .child(items)
            },
        ))
}

pub(super) fn other_menu() -> impl IntoElement {
    icon_menu(Lucide::Ellipsis, "breakpoint_policy.other", 26.)
        .child(
            icon_menu_action(
                Some(Lucide::Crosshair),
                tr("breakpoint_policy.instruction_title"),
                None,
                || begin(Kind::Instruction),
            )
            .test_id("breakpoint_policy.instruction"),
        )
        .child(
            icon_menu_action(
                Some(Lucide::CircleDot),
                tr("debugger.add_point"),
                None,
                || add(false),
            )
            .disabled(|| store::active_file_index().is_none()),
        )
        .child(
            icon_menu_action(
                Some(Lucide::CircleDot),
                tr("breakpoint_policy.add_column"),
                None,
                || add(true),
            )
            .disabled(|| store::active_file_index().is_none()),
        )
}

fn field(key: &'static str, module: bool) -> View {
    row()
        .w_full()
        .child(text(tr(key)).w(px(92.)).truncate().text_size(px(12.5)))
        .child(
            text_field()
                .test_id(key)
                .auto_focus(!module)
                .label(tr(key))
                .min_w(px(0.))
                .flex_1()
                .h(px(27.))
                .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                .style_when(
                    move || {
                        !module
                            && error().is_some()
                            && draft()
                                .with(|s| s.child.as_ref().is_some_and(|e| !e.name.is_empty()))
                    },
                    |s| s.border_color(|| theme().destructive),
                )
                .value(move || {
                    draft().with(|s| {
                        s.child
                            .as_ref()
                            .map(|e| {
                                if module {
                                    e.module.clone()
                                } else {
                                    e.name.clone()
                                }
                            })
                            .unwrap_or_default()
                    })
                })
                .on_change(move |value: &str| {
                    draft().update(|s| {
                        if let Some(entry) = &mut s.child {
                            if module {
                                entry.module = value.into()
                            } else {
                                entry.name = value.into()
                            }
                        }
                    })
                })
                .on_submit(|_: &str| accept()),
        )
}

fn dialog(kind: Kind) -> View {
    crate::modals::dismiss_on_escape(cancel);
    view()
        .size_full()
        .flex_col()
        .bg(|| theme().sidebar)
        .text_color(|| theme().foreground)
        .child(
            viewport::title_bar(32.).child(
                viewport::centered_title().child(
                    text(tr(kind.title()))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(13.)),
                ),
            ),
        )
        .child(
            scroll().flex_1().min_h(px(0.)).child(
                view()
                    .w_full()
                    .flex_col()
                    .px_3()
                    .pt_1()
                    .gap_2()
                    .child(field(kind.label(), false))
                    .child(when(
                        move || kind == Kind::Cpp,
                        || field("breakpoint_policy.module", true),
                    ))
                    .child(when(
                        || {
                            error().is_some()
                                && draft()
                                    .with(|s| s.child.as_ref().is_some_and(|e| !e.name.is_empty()))
                        },
                        || {
                            text(|| error().map_or_else(SharedString::default, |key| tr(key)()))
                                .test_id("breakpoint_policy.entry_error")
                                .text_size(px(12.))
                                .text_color(|| theme().destructive)
                        },
                    )),
            ),
        )
        .child(
            row()
                .w_full()
                .px_3()
                .pb_2()
                .pt_2()
                .gap_2()
                .border_t_1()
                .border_color(|| theme().border)
                .justify_end()
                .child(
                    secondary_button(tr("modals.cancel"), cancel)
                        .test_id("breakpoint_policy.cancel"),
                )
                .child(
                    primary_button(tr("modals.ok"), accept)
                        .test_id("breakpoint_policy.ok")
                        .disabled(|| error().is_some()),
                ),
        )
}

pub(super) fn windows() -> View {
    view().children(
        [
            (Kind::Ark, "breakpoint-ark", (284., 141.)),
            (Kind::Cpp, "breakpoint-cpp", (282., 180.)),
            (Kind::Instruction, "breakpoint-instruction", (284., 141.)),
        ]
        .map(|(kind, id, size)| {
            tool_window(
                id,
                WindowKind::Dialog,
                size,
                tr_string(kind.title()),
                move || draft().with(|s| s.child.as_ref().is_some_and(|e| e.kind == kind)),
                move |show| {
                    if !show
                        && draft()
                            .with_untracked(|s| s.child.as_ref().is_some_and(|e| e.kind == kind))
                    {
                        cancel()
                    }
                },
                move || dialog(kind),
            )
            .into_element()
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(s: &mut Draft, kind: Kind, name: &str, module: &str) {
        s.child = Some(Entry {
            kind,
            index: None,
            name: name.into(),
            module: module.into(),
        });
        s.accept_entry();
    }

    #[test]
    fn edit_accepts_an_optional_module_and_preserves_policy() {
        let mut s = Draft::default();
        add(&mut s, Kind::Cpp, " Foo::operator + ", " libfoo.so ");
        assert!(s.child.is_none());
        assert_eq!(s.selected, Some(0));
        assert_eq!(s.points[0].line, 0);
        assert!(s.points[0].file.as_os_str().is_empty());
        assert_eq!(
            policy::caption(&s.points[0], false),
            "libfoo.so!Foo::operator +"
        );
        s.points[0].temporary = true;
        s.points[0].verified = true;
        let mut e = Entry::existing(0, &s.points[0]).unwrap();
        e.module.clear();
        s.child = Some(e);
        s.accept_entry();
        assert_eq!(s.points.len(), 1);
        assert!(s.points[0].temporary && !s.points[0].verified);
        assert_eq!(policy::caption(&s.points[0], false), "Foo::operator +");
        add(&mut s, Kind::Cpp, "Foo::operator +", "");
        assert!(s.child.is_some());
        assert_eq!(s.points.len(), 1);
        add(&mut s, Kind::Cpp, "Foo::operator +", "libother.so");
        assert_eq!(s.points.len(), 2);
    }

    #[test]
    fn instruction_addresses_are_normalized_and_duplicate_entries_stay_open() {
        let mut s = Draft::default();
        for invalid in ["", "00", "0x", "0x-1", "0xABC\n!", "0x10000000000000000"] {
            add(&mut s, Kind::Instruction, invalid, "");
            assert!(s.child.is_some() && s.points.is_empty());
        }
        add(&mut s, Kind::Instruction, "0X00FfFf", "");
        assert_eq!(policy::caption(&s.points[0], false), "0xffff");
        add(&mut s, Kind::Instruction, "ffff", "");
        assert!(s.child.is_some());
        assert_eq!(s.points.len(), 1);
        add(&mut s, Kind::Ark, "Foo.bar", "");
        assert_eq!(s.points.len(), 2);
        assert_eq!(s.selected, Some(1));
        assert_eq!(Group::of(&s.points[1]), Group::Ark);
        s.child = Entry::existing(1, &s.points[1]);
        s.child.as_mut().unwrap().name.clear();
        s.accept_entry();
        assert!(s.child.is_some());
        assert_eq!(policy::caption(&s.points[1], false), "Foo.bar");
    }
}

//! Breakpoint identities and dependencies use source coordinates, never view order.
use super::*;
use crate::controls::{menu_action, popup_menu, select_trigger};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Group {
    File(PathBuf),
    Ark,
    Cpp,
    Instruction,
}

impl Group {
    pub(super) fn of(p: &Point) -> Self {
        match p.target {
            Target::Source => Self::File(p.file.clone()),
            Target::ArkSymbol { .. } => Self::Ark,
            Target::CppSymbol { .. } => Self::Cpp,
            Target::Instruction { .. } => Self::Instruction,
        }
    }

    pub(super) fn icon(&self) -> Lucide {
        match self {
            Self::File(_) => Lucide::CircleDot,
            Self::Ark | Self::Cpp => Lucide::Diamond,
            Self::Instruction => Lucide::Crosshair,
        }
    }

    pub(super) fn label(&self) -> String {
        match self {
            Self::File(path) => file_name(path),
            Self::Ark => tr_string("breakpoint_policy.ark")(),
            Self::Cpp => tr_string("breakpoint_policy.cpp")(),
            Self::Instruction => tr_string("breakpoint_policy.instruction")(),
        }
    }
}

pub(super) fn source(p: &Point) -> bool {
    matches!(p.target, Target::Source)
}

pub(super) fn missing_file(p: &Point) -> bool {
    source(p) && p.file.is_absolute() && !store::source_file_present(&p.file)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn relative_path(path: &Path) -> String {
    open_deveco_core::path::to_posix_rel_path(&store::current_project_root(), path)
        .unwrap_or_else(|| path.display().to_string())
}

pub(super) fn caption(p: &Point, full: bool) -> String {
    match &p.target {
        Target::Source => {
            let file = if full {
                relative_path(&p.file)
            } else {
                file_name(&p.file)
            };
            match p.column {
                Some(column) => format!("{file}:{}:{column}", p.line),
                None => format!("{file}:{}", p.line),
            }
        }
        Target::ArkSymbol { method } => method.clone(),
        Target::CppSymbol { symbol, module } => match module {
            Some(module) => format!("{module}!{symbol}"),
            None => symbol.clone(),
        },
        Target::Instruction { address } => address.clone(),
    }
}

pub(super) fn navigate(i: usize, project: Owner) {
    if draft().with_untracked(|s| s.points.get(i).is_some_and(source)) {
        jump_selected(project);
    } else {
        symbolic::edit(i);
    }
}

pub(super) fn invalid_hits(p: &Point) -> bool {
    p.hit_condition
        .as_deref()
        .is_some_and(|value| !open_deveco_core::valid_hit_condition(value))
}

fn column(raw: &str) -> Option<u32> {
    raw.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| raw.parse::<u32>().ok())
        .flatten()
        .filter(|&v| v > 0)
}

impl Draft {
    pub(super) fn select(&mut self, i: usize) {
        if let Some(p) = self.points.get(i) {
            self.selected = Some(i);
            self.native_selected = false;
            self.collapsed.remove(&Group::of(p));
        }
    }

    pub(super) fn insert(&mut self, point: Point) {
        let i = self
            .points
            .iter()
            .position(|p| p.same_location(&point))
            .unwrap_or_else(|| {
                self.points.push(point);
                self.points.len() - 1
            });
        self.select(i);
    }

    pub(super) fn remove(&mut self) {
        let Some(i) = self.selected.take().filter(|&i| i < self.points.len()) else {
            return;
        };
        let removed = self.points.remove(i);
        self.columns = std::mem::take(&mut self.columns)
            .into_iter()
            .filter(|(index, _)| *index != i)
            .map(|(index, value)| (if index > i { index - 1 } else { index }, value))
            .collect();
        if source(&removed)
            && !self.points.iter().any(|p| {
                source(p) && p.column.is_none() && p.file == removed.file && p.line == removed.line
            })
        {
            for p in &mut self.points {
                if p.after
                    .as_ref()
                    .is_some_and(|(f, l)| *f == removed.file && *l == removed.line)
                {
                    p.after = None;
                }
            }
        }
        if !self.points.is_empty() {
            self.select(i.min(self.points.len() - 1));
        }
    }

    // The protocol identifies prerequisites by file and line. Inline and
    // symbolic breakpoints can depend on a line, but cannot serve as that line.
    fn available(&self, owner: usize, mut candidate: usize) -> bool {
        for _ in 0..self.points.len() {
            let Some(p) = self.points.get(candidate) else {
                return false;
            };
            if candidate == owner || !source(p) || p.column.is_some() {
                return false;
            }
            let Some(key) = &p.after else { return true };
            let Some(next) = self.find_line(key) else {
                return false;
            };
            candidate = next;
        }
        false
    }

    fn find_line(&self, key: &(PathBuf, u32)) -> Option<usize> {
        self.points
            .iter()
            .position(|p| source(p) && p.column.is_none() && p.file == key.0 && p.line == key.1)
    }

    pub(super) fn error(&self, i: usize) -> Option<&'static str> {
        let point = self.points.get(i)?;
        if invalid_hits(point) {
            return Some("debugger.invalid");
        }
        if self
            .columns
            .get(&i)
            .is_some_and(|value| !value.is_empty() && column(value).is_none())
        {
            return Some("breakpoint_policy.invalid_column");
        }
        if self
            .points
            .iter()
            .enumerate()
            .any(|(j, p)| i != j && point.same_location(p))
        {
            return Some("breakpoint_policy.duplicate");
        }
        if let Some(key) = &point.after
            && !self.find_line(key).is_some_and(|j| self.available(i, j))
        {
            return Some("breakpoint_policy.invalid_dependency");
        }
        None
    }

    pub(super) fn first_error(&self) -> Option<(usize, &'static str)> {
        (0..self.points.len()).find_map(|i| self.error(i).map(|key| (i, key)))
    }
}

pub(super) fn controls(i: usize, is_source: bool) -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .gap_1()
        .child(
            row()
                .w_full()
                .flex_wrap()
                .child(
                    check(
                        "breakpoint_policy.suspend",
                        move || draft().with(|s| s.points.get(i).is_some_and(Point::suspends)),
                        move || {
                            draft().update(|s| {
                                if let Some(p) = s.points.get_mut(i) {
                                    p.suspend = Some(!p.suspends());
                                }
                            })
                        },
                    )
                    .test_id("breakpoint_policy.suspend"),
                )
                .child(
                    check(
                        "breakpoint_policy.once",
                        move || draft().with(|s| s.points.get(i).is_some_and(|p| p.temporary)),
                        move || {
                            draft().update(|s| {
                                if let Some(p) = s.points.get_mut(i) {
                                    p.temporary = !p.temporary;
                                }
                            })
                        },
                    )
                    .test_id("breakpoint_policy.once"),
                ),
        )
        .child(when(
            move || is_source,
            move || {
                row()
                    .w_full()
                    .child(
                        text(tr("breakpoint_policy.column"))
                            .w(px(135.))
                            .text_size(px(13.)),
                    )
                    .child(
                        text_field()
                            .test_id("breakpoint_policy.column")
                            .label(tr("breakpoint_policy.column"))
                            .placeholder(tr_string("breakpoint_policy.line"))
                            .min_w(px(0.))
                            .flex_1()
                            .hover(|s| s.border_color(|| theme().ring.opacity(0.65)))
                            .style_when(
                                move || {
                                    draft().with(|s| {
                                        s.error(i) == Some("breakpoint_policy.invalid_column")
                                    })
                                },
                                |s| s.border_color(|| theme().destructive),
                            )
                            .value(move || {
                                draft().with(|s| {
                                    s.columns
                                        .get(&i)
                                        .cloned()
                                        .or_else(|| s.points.get(i)?.column.map(|c| c.to_string()))
                                        .unwrap_or_default()
                                })
                            })
                            .on_change(move |value: &str| {
                                draft().update(|s| {
                                    if let Some(p) = s.points.get_mut(i) {
                                        s.columns.insert(i, value.to_owned());
                                        let parsed = column(value);
                                        if (value.is_empty() || parsed.is_some())
                                            && parsed != p.column
                                        {
                                            p.column = parsed;
                                            p.verified = false;
                                        }
                                    }
                                })
                            }),
                    )
            },
        ))
}

pub(super) fn dependency(i: usize) -> impl IntoElement {
    let choices = computed(move || {
        draft().with(|s| {
            s.points
                .iter()
                .enumerate()
                .filter(|(j, _)| s.available(i, *j))
                .map(|(_, p)| ((p.file.clone(), p.line), caption(p, true)))
                .collect::<Vec<_>>()
        })
    });
    let choose = move |key: Option<(PathBuf, u32)>| {
        draft().update(|s| {
            if let Some(p) = s.points.get_mut(i) {
                p.after = key;
            }
        })
    };
    row()
        .w_full()
        .flex_wrap()
        .child(text(tr("breakpoint_policy.after")).text_size(px(13.)))
        .child(
            popup_menu()
                .trigger(
                    select_trigger()
                        .min_w(px(152.))
                        .max_w(relative(1.))
                        .h(px(28.))
                        .label(tr("breakpoint_policy.after"))
                        .test_id("breakpoint_policy.after")
                        .child(
                            text(move || {
                                draft().with(|s| {
                                    s.points.get(i).and_then(|p| p.after.as_ref()).map_or_else(
                                        tr_string("breakpoint_policy.none"),
                                        |(path, line)| format!("{}:{line}", relative_path(path)),
                                    )
                                })
                            })
                            .min_w(px(0.))
                            .flex_1()
                            .truncate()
                            .text_size(px(13.)),
                        )
                        .child(lucide_icon(Lucide::ChevronDown, 14., || {
                            color(theme().muted_foreground)
                        })),
                )
                .child(menu_action(tr("breakpoint_policy.none"), move || {
                    choose(None)
                }))
                .child(dynamic(move || {
                    choices
                        .get()
                        .into_iter()
                        .map(|(key, label)| {
                            menu_action(label, move || choose(Some(key.clone()))).into_element()
                        })
                        .collect::<Vec<_>>()
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(line: u32, column: Option<u32>) -> Point {
        Point {
            file: "Source.ets".into(),
            line,
            column,
            ..Default::default()
        }
    }

    #[test]
    fn columns_and_hit_counts_validate_their_own_row_after_removal() {
        let mut s = Draft::default();
        s.insert(point(2, None));
        s.insert(point(2, Some(8)));
        s.insert(point(2, None));
        assert_eq!(s.points.len(), 2);
        assert_eq!(s.selected, Some(0));
        assert_eq!(caption(&s.points[1], false), "Source.ets:2:8");
        for raw in ["0", "-1", "4294967296", "+1", "1.0"] {
            s.columns.insert(1, raw.to_owned());
            assert_eq!(
                s.first_error(),
                Some((1, "breakpoint_policy.invalid_column"))
            );
        }
        s.remove();
        assert_eq!(
            s.first_error(),
            Some((0, "breakpoint_policy.invalid_column"))
        );
        s.columns.insert(0, "8".into());
        assert!(s.first_error().is_none());
        for (value, valid) in [
            ("0", false),
            ("2", true),
            (">= 5", true),
            ("%3", true),
            ("% 0", false),
            ("1;2", false),
        ] {
            s.points[0].hit_condition = Some(value.to_owned());
            assert_eq!(s.first_error().is_none(), valid, "{value}");
        }
    }

    #[test]
    fn dependencies_are_acyclic_and_do_not_follow_an_inline_breakpoint() {
        let mut s = Draft::default();
        for line in 1..=3 {
            s.insert(point(line, None));
        }
        s.insert(point(1, Some(3)));
        let key = |line| (PathBuf::from("Source.ets"), line);
        s.points[1].after = Some(key(1));
        s.points[2].after = Some(key(2));
        assert!(s.available(2, 0));
        assert!(!s.available(0, 2));
        assert!(!s.available(2, 3));
        assert!(!s.available(1, 1));
        s.points[0].after = Some(key(3));
        assert_eq!(
            s.first_error(),
            Some((0, "breakpoint_policy.invalid_dependency"))
        );
        s.select(0);
        s.remove();
        assert_eq!(s.points[0].after, None);
        assert_eq!(s.points[1].after, Some(key(2)));
        assert!(s.first_error().is_none());
    }

    #[test]
    fn duplicate_columns_are_rejected_and_logpoint_suspension_is_explicit() {
        let mut s = Draft::default();
        s.insert(point(1, None));
        s.insert(point(1, Some(2)));
        s.points[0].column = Some(2);
        assert_eq!(s.first_error(), Some((0, "breakpoint_policy.duplicate")));
        s.points[0].column = None;
        assert!(s.first_error().is_none());
        let point = &mut s.points[1];
        point.log_message = Some("x={x}".into());
        assert!(!point.suspends());
        point.suspend = Some(true);
        assert!(point.suspends());
    }
}

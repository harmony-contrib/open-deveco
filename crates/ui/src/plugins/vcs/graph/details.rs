//! Commit details use real parents, not the graph's path-simplified edges.
use super::*;

fn jump(root: PathBuf, id: String) {
    let state = crate::projects::local::<Log>();
    if state.with_untracked(|s| s.rows.iter().any(|r| r.root == root && r.commit.id == id)) {
        select(root, id);
        return;
    }
    state.update(|s| {
        s.filter_by(None);
        s.path = None;
        s.filter = vcs::LogFilter {
            search: vcs::LogSearch {
                text: id,
                jump: true,
                ..Default::default()
            },
            ..Default::default()
        };
        s.excluded = store::git::roots()
            .repos
            .into_iter()
            .filter(|r| r != &root)
            .collect();
    });
    load(false);
}

fn highlight(label: String, action: impl Fn() + 'static) -> impl IntoElement {
    button()
        .px_1()
        .rounded(px(3.))
        .hover(|s| s.bg(|| theme().accent))
        .on_press(action)
        .child(text(label).text_size(px(11.5)).text_color(|| theme().ring))
}

fn links(message: &str) -> impl Iterator<Item = &str> {
    message
        .split_whitespace()
        .map(|word| word.trim_matches(['(', ')', '[', ']', '<', '>', ',', '.', '"']))
        .filter(|word| {
            (word.starts_with("https://") || word.starts_with("http://"))
                && !word.contains(char::is_control)
        })
}

pub(super) fn render(state: &Log, subject: &str, author: String) -> AnyElement {
    let mut info = view()
        .w_full()
        .min_w(px(0.))
        .flex_col()
        .gap_1()
        .px_2()
        .py_1();
    let details = state.details.as_deref();
    let message = match details {
        Some(vcs::Snapshot::Details { message, .. }) => message.as_str(),
        _ => subject,
    };
    let (title, body) = message.split_once('\n').unwrap_or((message, ""));
    info = info.child(
        text(title.to_owned())
            .w_full()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(12.5))
            .text_color(|| theme().foreground),
    );
    if !body.is_empty() {
        info = info.child(
            text(body.to_owned())
                .w_full()
                .text_size(px(12.))
                .text_color(|| theme().foreground),
        );
    }
    for link in links(message) {
        let url = link.to_owned();
        info = info.child(highlight(url.clone(), move || {
            drop(nsh_core::element::open_url(url.clone()))
        }));
    }
    info = info.child(
        text(author)
            .w_full()
            .text_size(px(11.))
            .text_color(|| theme().muted_foreground),
    );
    if let Some(vcs::Snapshot::Details {
        parents,
        references,
        ..
    }) = details
    {
        if !parents.is_empty() {
            let mut row = view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .gap_1()
                .items_center()
                .child(
                    text(tr("vcs.parents"))
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                );
            for parent in parents {
                let id = parent.clone();
                let root = state.selected_root.clone();
                row = row.child(highlight(format!("{id:.8}"), move || {
                    jump(root.clone(), id.clone())
                }));
            }
            info = info.child(row);
        }
        let mut tags = view().w_full().flex_row().flex_wrap().gap_1();
        for item in references {
            let icon = if item.kind == vcs::RefKind::Tag {
                Lucide::Tag
            } else {
                Lucide::GitBranch
            };
            tags = tags.child(
                view()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .px_1()
                    .rounded(px(4.))
                    .bg(|| theme().accent)
                    .child(lucide_icon(icon, 11., || color(theme().ring)))
                    .child(
                        text(item.name.clone())
                            .text_size(px(11.))
                            .text_color(|| theme().foreground),
                    ),
            );
        }
        info = info.child(tags);
    }
    scroll()
        .w_full()
        .flex_1()
        .min_h(px(0.))
        .child(info)
        .into_element()
}

#[test]
fn commit_links_allow_only_web_targets() {
    assert_eq!(links("See <https://example.org/test>\n(file:///tmp/file) javascript:alert() http://localhost/test.").collect::<Vec<_>>(),
        ["https://example.org/test","http://localhost/test"]);
}

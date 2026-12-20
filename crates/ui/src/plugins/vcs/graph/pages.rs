//! Interleave independent logs without reordering ancestors inside a root.
use super::*;
use std::collections::VecDeque;

#[derive(Clone, PartialEq)]
pub(super) struct Entry {
    pub root: PathBuf,
    pub scope: usize,
    pub graph: GraphRow,
}

impl std::ops::Deref for Entry {
    type Target = GraphRow;
    fn deref(&self) -> &Self::Target {
        &self.graph
    }
}

fn weave(mut queues: Vec<VecDeque<Entry>>) -> Vec<Entry> {
    let mut rows = Vec::new();
    while let Some(queue) = queues
        .iter_mut()
        .filter(|q| !q.is_empty())
        .max_by_key(|q| q[0].timestamp)
    {
        rows.push(queue.pop_front().expect("nonempty queue"));
    }
    rows
}

pub(super) struct Page {
    pub rows: Vec<Entry>,
    pub more: bool,
    pub errors: Vec<String>,
}

pub(super) fn load(state: Log, append: bool, finish: impl FnOnce(Result<Page, String>) + 'static) {
    let project = app_services().project;
    let roots = store::git::roots().repos;
    let active = state.root.clone();
    let log_error = nsh_core::t!("failures.git_log");
    background_task(
        move |_| {
            let mut queues = Vec::new();
            let mut next = false;
            let mut errors = Vec::new();
            for (scope, root) in roots.into_iter().enumerate() {
                if state.excluded.contains(&root) || (state.branch.is_some() && state.root != root)
                {
                    continue;
                }
                let mut queue = VecDeque::new();
                if append {
                    queue.extend(state.rows.iter().filter(|r| r.root == root).cloned());
                }
                let response = project.git_vcs(
                    &root,
                    &Request {
                        provider: String::new(),
                        generation: 0,
                        git: None,
                        confirmation: None,
                        operation: Operation::GraphPage {
                            skip: queue.len(),
                            path: state.path.clone(),
                            branch: state.branch.clone(),
                            filter: state.filter.clone(),
                        },
                    },
                );
                let (rows, more) = match response {
                    Ok(Response::Graph { rows, more }) => (rows, more),
                    Ok(_) => return Err(log_error),
                    Err(e) => {
                        // One inaccessible worktree must not hide the other logs.
                        errors.push(format!("{} · {e}", root.display()));
                        queues.push(queue);
                        continue;
                    }
                };
                next |= more;
                queue.extend(rows.into_iter().map(|graph| Entry {
                    root: root.clone(),
                    scope,
                    graph,
                }));
                queues.push(queue);
            }
            Ok(Page {
                rows: weave(queues),
                more: next,
                errors,
            })
        },
        move |result| {
            if store::git::selected().as_ref() == Some(&active) {
                finish(result)
            }
        },
    );
}

#[test]
fn shared_hashes_and_skewed_clocks_keep_two_histories_independent() {
    let entry = |scope: usize, timestamp: i64, id: &str| Entry {
        root: PathBuf::from(scope.to_string()),
        scope,
        graph: GraphRow {
            timestamp,
            parents: vec![],
            refs: String::new(),
            commit: vcs::Commit {
                id: id.to_owned(),
                author: String::new(),
                date: String::new(),
                message: String::new(),
            },
        },
    };
    let rows = weave(vec![
        VecDeque::from([entry(0, 10, "tip"), entry(0, 100, "base")]),
        VecDeque::from([entry(1, 20, "tip"), entry(1, 5, "base")]),
    ]);
    assert_eq!(
        rows.iter()
            .map(|r| (r.scope, r.commit.id.as_str()))
            .collect::<Vec<_>>(),
        [(1, "tip"), (0, "tip"), (0, "base"), (1, "base")]
    );
}

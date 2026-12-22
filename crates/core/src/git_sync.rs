//! Native multi-root Git reviews. These never cross the plugin boundary.
use crate::plugin::vcs::{Operation, Preview, Workflow};
use std::path::PathBuf;

pub fn supported(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::CreateBranch { .. }
            | Operation::SwitchBranch { .. }
            | Operation::MergeBranch { .. }
            | Operation::Merge { .. }
            | Operation::Track { .. }
            | Operation::Commit { .. }
            | Operation::Workflow(Workflow::Commit {
                only: None,
                options: crate::plugin::vcs::CommitOptions { amend: false, .. },
                ..
            })
            | Operation::Pull
            | Operation::Push
            | Operation::Fetch
            | Operation::Workflow(Workflow::Update { .. })
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub root: PathBuf,
    pub branch: String,
    pub head: String,
    /// None means this root already has the requested state (or no staged
    /// changes). It still participates in the all-roots preflight.
    pub preview: Option<Preview>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub operation: Operation,
    pub generation: u64,
    pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// Successfully completed writes in execution order, excluding no-ops.
    pub completed: Vec<PathBuf>,
    /// First failure. Later steps were not attempted. The original revisions
    /// needed for manual recovery remain in the reviewed Plan.
    pub failed: Option<(PathBuf, String)>,
}

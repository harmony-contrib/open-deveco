//! Physical editor groups form a recursive split tree. Every leaf owns its
//! own tabs, active document and view state; the focused group's state is
//! mirrored into `IdeState` so single-pane tools keep working unchanged.
use super::*;
use crate::services::app_services;
use open_deveco_core::model::TabInsertion;

/// Stable identity of an editor group. `0` is always the primary group and
/// `1` is reserved for the legacy secondary split group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub usize);

impl GroupId {
    pub(crate) const PRIMARY: Self = Self(0);
    pub(crate) const SPLIT: Self = Self(1);

    pub(crate) fn index(self) -> usize {
        self.0
    }
    pub(crate) fn is_primary(self) -> bool {
        self.0 == 0
    }
    pub(crate) fn legacy_split(self) -> bool {
        self.0 != 0
    }
    pub(crate) fn label(self) -> SharedString {
        format!("P{}", self.0 + 1).into()
    }
    /// Test-id prefix kept compatible with the two-pane era.
    pub(crate) fn prefix(self) -> SharedString {
        match self.0 {
            0 => SharedString::default(),
            1 => "split-".into(),
            other => format!("pane{other}-").into(),
        }
    }
}

impl From<bool> for GroupId {
    fn from(split: bool) -> Self {
        if split { Self::SPLIT } else { Self::PRIMARY }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SplitAxis {
    #[default]
    Horizontal,
    Vertical,
}

impl SplitAxis {
    pub(crate) fn direction(self) -> SplitDirection {
        match self {
            Self::Horizontal => SplitDirection::Right,
            Self::Vertical => SplitDirection::Down,
        }
    }
    fn toggled(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

impl From<SplitDirection> for SplitAxis {
    fn from(direction: SplitDirection) -> Self {
        match direction {
            SplitDirection::Right => Self::Horizontal,
            SplitDirection::Down => Self::Vertical,
        }
    }
}

/// Minimum size of an editor group panel along its split axis. Matches the
/// `min_size` applied to each rendered resizable panel.
pub(crate) const EDITOR_PANE_MIN: f32 = 140.0;
/// Step used by keyboard and menu stretching, matching the tool window
/// resize step so both splitter actions feel the same.
const STRETCH_STEP: f32 = super::dock::RESIZE_STEP;
/// Used when a branch has not reported its layout extent yet, so store-only
/// availability checks and tests still have stable pixel bounds.
const DEFAULT_SPLIT_EXTENT: f32 = 800.0;
const STRETCH_EPSILON: f32 = 1e-4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StretchDirection {
    Left,
    Right,
    Top,
    Bottom,
}

impl StretchDirection {
    pub(crate) const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub(crate) fn action_key(self) -> &'static str {
        match self {
            Self::Left => "editor.stretch_left",
            Self::Right => "editor.stretch_right",
            Self::Top => "editor.stretch_top",
            Self::Bottom => "editor.stretch_bottom",
        }
    }

    pub(crate) fn label_key(self) -> &'static str {
        match self {
            Self::Left => "editor.stretch_direction_left",
            Self::Right => "editor.stretch_direction_right",
            Self::Top => "editor.stretch_direction_top",
            Self::Bottom => "editor.stretch_direction_bottom",
        }
    }

    fn axis(self) -> SplitAxis {
        match self {
            Self::Left | Self::Right => SplitAxis::Horizontal,
            Self::Top | Self::Bottom => SplitAxis::Vertical,
        }
    }

    /// Moving the splitter right or down grows the first (left/top) child.
    fn moves_positive(self) -> bool {
        matches!(self, Self::Right | Self::Bottom)
    }

    /// Whether the nearest splitter on the direction's own side is preferred.
    fn prefers_before(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StretchAvailability {
    Enabled,
    /// The focused group has no adjacent splitter along the requested axis.
    #[default]
    Unavailable,
    /// The adjacent splitter cannot move further without shrinking a group
    /// below its minimum size.
    InsufficientSpace,
}

impl StretchAvailability {
    pub(crate) fn enabled(self) -> bool {
        self == Self::Enabled
    }

    pub(crate) fn detail_key(self) -> Option<&'static str> {
        match self {
            Self::Enabled => None,
            Self::Unavailable => Some("editor.stretch_unavailable"),
            Self::InsufficientSpace => Some("editor.stretch_unavailable_space"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StretchState {
    pub left: StretchAvailability,
    pub right: StretchAvailability,
    pub top: StretchAvailability,
    pub bottom: StretchAvailability,
}

impl StretchState {
    pub(crate) fn get(self, direction: StretchDirection) -> StretchAvailability {
        match direction {
            StretchDirection::Left => self.left,
            StretchDirection::Right => self.right,
            StretchDirection::Top => self.top,
            StretchDirection::Bottom => self.bottom,
        }
    }
}

#[derive(Clone)]
pub(super) struct EditorGroup {
    pub id: GroupId,
    /// Explicit tab order for secondary groups. The primary group keeps the
    /// workspace-wide `open_tabs` order minus `primary_excluded` tabs.
    pub tabs: Vec<usize>,
    pub active: Option<usize>,
    pub preview: Option<usize>,
    pub last_lines: std::collections::HashMap<PathBuf, u32>,
    /// 0-based caret owned by an unfocused group.
    pub cursor: (u32, u32),
    pub diagnostics: Vec<Diagnostic>,
    pub folds: Vec<FoldingRange>,
}

impl EditorGroup {
    fn new(id: GroupId) -> Self {
        Self {
            id,
            tabs: Vec::new(),
            active: None,
            preview: None,
            last_lines: std::collections::HashMap::new(),
            cursor: (0, 0),
            diagnostics: Vec::new(),
            folds: Vec::new(),
        }
    }
}

/// Recursive binary/N-way split tree (IntelliJ's Splitter model).
#[derive(Clone)]
pub(super) enum SplitNode {
    Leaf(EditorGroup),
    Branch {
        axis: SplitAxis,
        children: Vec<SplitNode>,
        weights: Vec<f32>,
    },
}

impl SplitNode {
    fn leaf_count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Branch { children, .. } => children.iter().map(Self::leaf_count).sum(),
        }
    }

    /// Smallest extent this subtree needs along `axis` while keeping every
    /// nested leaf at or above the editor pane minimum.
    fn min_extent(&self, axis: SplitAxis) -> f32 {
        match self {
            Self::Leaf(_) => EDITOR_PANE_MIN,
            Self::Branch {
                axis: branch_axis,
                children,
                ..
            } => {
                if *branch_axis == axis {
                    children
                        .iter()
                        .map(|child| child.min_extent(axis))
                        .sum::<f32>()
                        + children.len().saturating_sub(1) as f32
                } else {
                    children
                        .iter()
                        .map(|child| child.min_extent(axis))
                        .fold(0.0, f32::max)
                }
            }
        }
    }

    fn contains_leaf(&self, target: GroupId) -> bool {
        match self {
            Self::Leaf(group) => group.id == target,
            Self::Branch { children, .. } => children.iter().any(|c| c.contains_leaf(target)),
        }
    }

    fn group(&self, id: GroupId) -> Option<&EditorGroup> {
        match self {
            Self::Leaf(group) => (group.id == id).then_some(group),
            Self::Branch { children, .. } => children.iter().find_map(|c| c.group(id)),
        }
    }

    fn group_mut(&mut self, id: GroupId) -> Option<&mut EditorGroup> {
        match self {
            Self::Leaf(group) => (group.id == id).then_some(group),
            Self::Branch { children, .. } => children.iter_mut().find_map(|c| c.group_mut(id)),
        }
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a EditorGroup>) {
        match self {
            Self::Leaf(group) => out.push(group),
            Self::Branch { children, .. } => {
                for child in children {
                    child.collect(out);
                }
            }
        }
    }
}

/// Structural projection used by the renderer. Weights are intentionally
/// excluded so dragging a splitter does not remount editor instances.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LayoutNode {
    Leaf(GroupId),
    Branch {
        axis: SplitAxis,
        children: Vec<LayoutNode>,
    },
}

fn layout_of(node: &SplitNode) -> LayoutNode {
    match node {
        SplitNode::Leaf(group) => LayoutNode::Leaf(group.id),
        SplitNode::Branch { axis, children, .. } => LayoutNode::Branch {
            axis: *axis,
            children: children.iter().map(layout_of).collect(),
        },
    }
}

fn split_node(
    node: &mut SplitNode,
    target: GroupId,
    axis: SplitAxis,
    new_leaf: &SplitNode,
) -> bool {
    match node {
        SplitNode::Leaf(group) if group.id == target => {
            let old = node.clone();
            *node = SplitNode::Branch {
                axis,
                children: vec![old, new_leaf.clone()],
                weights: vec![0.5, 0.5],
            };
            true
        }
        SplitNode::Branch {
            axis: existing,
            children,
            weights,
        } => {
            if *existing == axis
                && let Some(pos) = children
                    .iter()
                    .position(|c| matches!(c, SplitNode::Leaf(g) if g.id == target))
            {
                let weight = weights.get(pos).copied().unwrap_or(1.0);
                let old_len = children.len();
                children.insert(pos + 1, new_leaf.clone());
                if weights.len() == old_len {
                    weights[pos] = weight / 2.0;
                    weights.insert(pos + 1, weight / 2.0);
                } else {
                    weights.resize(children.len(), 1.0);
                }
                return true;
            }
            for child in children.iter_mut() {
                if matches!(child, SplitNode::Leaf(group) if group.id == target) {
                    let old = child.clone();
                    *child = SplitNode::Branch {
                        axis,
                        children: vec![old, new_leaf.clone()],
                        weights: vec![0.5, 0.5],
                    };
                    return true;
                }
                if matches!(child, SplitNode::Leaf(_)) {
                    continue;
                }
                if split_node(child, target, axis, new_leaf) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

fn remove_leaf(node: &mut SplitNode, target: GroupId) -> Option<EditorGroup> {
    let SplitNode::Branch {
        children, weights, ..
    } = node
    else {
        return None;
    };
    if let Some(pos) = children
        .iter()
        .position(|c| matches!(c, SplitNode::Leaf(g) if g.id == target))
    {
        let SplitNode::Leaf(group) = children.remove(pos) else {
            unreachable!("matched a leaf");
        };
        if pos < weights.len() {
            weights.remove(pos);
        }
        if weights.is_empty() {
            weights.extend(children.iter().map(|_| 1.0));
        }
        if children.len() == 1 {
            *node = children.remove(0);
        }
        return Some(group);
    }
    let mut removed = None;
    for child in children.iter_mut() {
        if matches!(child, SplitNode::Leaf(_)) {
            continue;
        }
        if let Some(group) = remove_leaf(child, target) {
            removed = Some(group);
            break;
        }
    }
    if removed.is_some() && children.len() == 1 {
        *node = children.remove(0);
    }
    removed
}

fn weights_at<'a>(node: &'a SplitNode, path: &[usize]) -> Option<&'a Vec<f32>> {
    if path.is_empty() {
        return match node {
            SplitNode::Branch { weights, .. } => Some(weights),
            _ => None,
        };
    }
    let SplitNode::Branch { children, .. } = node else {
        return None;
    };
    let child = children.get(path[0])?;
    weights_at(child, &path[1..])
}

fn weights_at_mut<'a>(node: &'a mut SplitNode, path: &[usize]) -> Option<&'a mut Vec<f32>> {
    if path.is_empty() {
        return match node {
            SplitNode::Branch { weights, .. } => Some(weights),
            _ => None,
        };
    }
    let SplitNode::Branch { children, .. } = node else {
        return None;
    };
    let child = children.get_mut(path[0])?;
    weights_at_mut(child, &path[1..])
}

fn rekey_leaf(node: &mut SplitNode, from: GroupId, to: GroupId) {
    match node {
        SplitNode::Leaf(group) => {
            if group.id == from {
                group.id = to;
            }
        }
        SplitNode::Branch { children, .. } => {
            for child in children {
                rekey_leaf(child, from, to);
            }
        }
    }
}

/// Toggle the orientation of the nearest enclosing split branch of `target`.
/// Nested layouts only rotate the layer that directly owns the focused leaf;
/// sibling branches and every leaf's state stay untouched.
fn toggle_layer_axis(node: &mut SplitNode, target: GroupId) -> bool {
    let SplitNode::Branch { axis, children, .. } = node else {
        return false;
    };
    if children
        .iter()
        .any(|child| matches!(child, SplitNode::Leaf(group) if group.id == target))
    {
        *axis = axis.toggled();
        return true;
    }
    children
        .iter_mut()
        .any(|child| toggle_layer_axis(child, target))
}

fn first_leaf(node: &SplitNode) -> Option<GroupId> {
    match node {
        SplitNode::Leaf(group) => Some(group.id),
        SplitNode::Branch { children, .. } => children.iter().find_map(first_leaf),
    }
}

fn last_leaf(node: &SplitNode) -> Option<GroupId> {
    match node {
        SplitNode::Leaf(group) => Some(group.id),
        SplitNode::Branch { children, .. } => children.iter().rev().find_map(last_leaf),
    }
}

/// Nearest sibling leaf used as the merge destination when closing a group.
fn sibling_leaf(node: &SplitNode, target: GroupId) -> Option<GroupId> {
    let SplitNode::Branch { children, .. } = node else {
        return None;
    };
    if let Some(pos) = children
        .iter()
        .position(|c| matches!(c, SplitNode::Leaf(g) if g.id == target))
    {
        if pos > 0 {
            return last_leaf(&children[pos - 1]);
        }
        return children.get(pos + 1).and_then(first_leaf);
    }
    children
        .iter()
        .find_map(|child| sibling_leaf(child, target))
}

#[derive(Clone)]
struct LeafStep {
    branch_path: Vec<usize>,
    axis: SplitAxis,
    index: usize,
    count: usize,
}

fn leaf_steps(node: &SplitNode, target: GroupId) -> Option<Vec<LeafStep>> {
    fn walk(
        node: &SplitNode,
        target: GroupId,
        path: &mut Vec<usize>,
        steps: &mut Vec<LeafStep>,
    ) -> bool {
        match node {
            SplitNode::Leaf(group) => group.id == target,
            SplitNode::Branch { axis, children, .. } => {
                for (index, child) in children.iter().enumerate() {
                    if !child.contains_leaf(target) {
                        continue;
                    }
                    steps.push(LeafStep {
                        branch_path: path.clone(),
                        axis: *axis,
                        index,
                        count: children.len(),
                    });
                    if matches!(child, SplitNode::Leaf(_)) {
                        return true;
                    }
                    path.push(index);
                    let found = walk(child, target, path, steps);
                    path.pop();
                    if found {
                        return true;
                    }
                }
                false
            }
        }
    }
    let mut steps = Vec::new();
    let mut path = Vec::new();
    walk(node, target, &mut path, &mut steps).then_some(steps)
}

fn node_at<'a>(node: &'a SplitNode, path: &[usize]) -> Option<&'a SplitNode> {
    let Some((&index, rest)) = path.split_first() else {
        return Some(node);
    };
    let SplitNode::Branch { children, .. } = node else {
        return None;
    };
    node_at(children.get(index)?, rest)
}

#[derive(Clone, Debug)]
struct SplitterTarget {
    branch_path: Vec<usize>,
    pair: usize,
    move_positive: bool,
}

struct StretchPlan {
    branch_path: Vec<usize>,
    pair: usize,
    move_positive: bool,
    weights: Vec<f32>,
    min_a: f32,
    min_b: f32,
    content: f32,
}

impl StretchPlan {
    fn limit(&self) -> f32 {
        let a = self.weights[self.pair];
        let b = self.weights[self.pair + 1];
        if self.move_positive {
            b - self.min_b
        } else {
            a - self.min_a
        }
    }

    fn delta(&self) -> Option<f32> {
        let limit = self.limit();
        if !limit.is_finite() || limit <= STRETCH_EPSILON {
            return None;
        }
        let step = STRETCH_STEP / self.content;
        if !step.is_finite() || step <= 0.0 {
            return None;
        }
        let delta = step.min(limit);
        (delta > STRETCH_EPSILON).then_some(delta)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Presentation {
    pub(super) wrap: Option<bool>,
    pub(super) zoom: i16,
}

#[derive(Clone)]
pub(super) struct Groups {
    pub tree: SplitNode,
    pub focused: GroupId,
    pub next_id: usize,
    /// Tabs which live only in secondary groups (not in the primary group).
    pub primary_excluded: HashSet<usize>,
    pub closed: Vec<PathBuf>,
    pub presentation: std::collections::HashMap<PathBuf, Presentation>,
    /// Temporarily maximized group. The split tree and its weights stay
    /// intact so restoring returns to the previous layout ratios.
    pub maximized: Option<GroupId>,
    /// Last measured extent (width for horizontal branches, height for
    /// vertical ones) of each split branch, keyed by its child-index path.
    pub(super) extents: HashMap<Vec<usize>, f32>,
}

impl Default for Groups {
    fn default() -> Self {
        Self {
            tree: SplitNode::Leaf(EditorGroup::new(GroupId::PRIMARY)),
            focused: GroupId::PRIMARY,
            next_id: 2,
            primary_excluded: HashSet::new(),
            closed: Vec::new(),
            presentation: std::collections::HashMap::new(),
            maximized: None,
            extents: HashMap::new(),
        }
    }
}

impl Groups {
    pub(super) fn group(&self, id: GroupId) -> Option<&EditorGroup> {
        self.tree.group(id)
    }
    pub(super) fn group_mut(&mut self, id: GroupId) -> Option<&mut EditorGroup> {
        self.tree.group_mut(id)
    }
    pub(super) fn has_group(&self, id: GroupId) -> bool {
        self.tree.group(id).is_some()
    }
    pub(super) fn leaf_count(&self) -> usize {
        self.tree.leaf_count()
    }
    /// Leaves in visual order (left-to-right, top-to-bottom).
    pub(super) fn group_ids(&self) -> Vec<GroupId> {
        let mut groups = Vec::new();
        self.tree.collect(&mut groups);
        groups.into_iter().map(|g| g.id).collect()
    }
    pub(super) fn contains(&self, id: GroupId, index: usize) -> bool {
        if id.is_primary() {
            self.has_group(GroupId::PRIMARY) && !self.primary_excluded.contains(&index)
        } else {
            self.group(id).is_some_and(|g| g.tabs.contains(&index))
        }
    }
    pub(super) fn membership_count(&self, index: usize) -> usize {
        let mut count = usize::from(self.contains(GroupId::PRIMARY, index));
        for id in self.group_ids() {
            if !id.is_primary() && self.contains(id, index) {
                count += 1;
            }
        }
        count
    }
    pub(super) fn is_final_view(&self, id: GroupId, index: usize) -> bool {
        self.contains(id, index) && self.membership_count(index) <= 1
    }
    pub(super) fn layout_shape(&self) -> LayoutNode {
        match self.maximized {
            Some(id) if self.has_group(id) => LayoutNode::Leaf(id),
            _ => layout_of(&self.tree),
        }
    }
    /// Enter maximize for the focused group, or restore the split layout.
    pub(super) fn toggle_maximized(&mut self) -> bool {
        if self.maximized.is_some() {
            self.maximized = None;
            return true;
        }
        if self.leaf_count() <= 1 || !self.has_group(self.focused) {
            return false;
        }
        self.maximized = Some(self.focused);
        true
    }
    pub(super) fn can_toggle_maximized(&self) -> bool {
        self.maximized.is_some() || (self.leaf_count() > 1 && self.has_group(self.focused))
    }
    pub(super) fn is_maximized(&self) -> bool {
        self.maximized.is_some_and(|id| self.has_group(id))
    }
    pub(super) fn root_axis(&self) -> Option<SplitAxis> {
        match &self.tree {
            SplitNode::Branch { axis, .. } => Some(*axis),
            SplitNode::Leaf(_) => None,
        }
    }
    fn allocate_id(&mut self) -> GroupId {
        if !self.has_group(GroupId::SPLIT) {
            return GroupId::SPLIT;
        }
        let mut id = self.next_id.max(2);
        while self.has_group(GroupId(id)) {
            id += 1;
        }
        self.next_id = id + 1;
        GroupId(id)
    }
    /// Split `target` along `axis`, inserting the new sibling next to it.
    pub(super) fn split_group(
        &mut self,
        target: GroupId,
        direction: SplitDirection,
    ) -> Option<GroupId> {
        if !self.has_group(target) {
            return None;
        }
        let id = self.allocate_id();
        let leaf = SplitNode::Leaf(EditorGroup::new(id));
        split_node(&mut self.tree, target, SplitAxis::from(direction), &leaf).then_some(id)
    }
    /// Whether the focused group has a split layer whose orientation can be
    /// toggled. A single group has nothing to rotate.
    pub(super) fn can_toggle_orientation(&self) -> bool {
        self.leaf_count() > 1 && self.has_group(self.focused)
    }
    /// Change the orientation of the split layer containing the focused group
    /// without adding or removing groups. Returns whether an axis changed.
    pub(super) fn toggle_orientation(&mut self) -> bool {
        if !self.can_toggle_orientation() {
            return false;
        }
        toggle_layer_axis(&mut self.tree, self.focused)
    }
    /// Remove a leaf from the tree and return its tabs. A branch with one
    /// remaining child is collapsed automatically.
    pub(super) fn remove_group(&mut self, id: GroupId) -> Option<EditorGroup> {
        if matches!(self.tree, SplitNode::Leaf(_)) || !self.has_group(id) {
            return None;
        }
        remove_leaf(&mut self.tree, id)
    }
    pub(super) fn rekey_group(&mut self, from: GroupId, to: GroupId) {
        if from == to {
            return;
        }
        rekey_leaf(&mut self.tree, from, to);
        if self.focused == from {
            self.focused = to;
        }
        if self.maximized == Some(from) {
            self.maximized = Some(to);
        }
    }
    /// Neighbor in visual order used when moving a tab to the opposite group.
    pub(super) fn opposite_group(&self, from: GroupId) -> Option<GroupId> {
        let ids = self.group_ids();
        if ids.len() < 2 {
            return None;
        }
        let pos = ids.iter().position(|&id| id == from)?;
        if pos + 1 < ids.len() {
            Some(ids[pos + 1])
        } else {
            Some(ids[pos - 1])
        }
    }
    /// Adjacent group in visual order, wrapping at either end.
    pub(super) fn adjacent_group(&self, from: GroupId, forward: bool) -> Option<GroupId> {
        let ids = self.group_ids();
        if ids.len() < 2 {
            return None;
        }
        let pos = ids.iter().position(|&id| id == from)?;
        let offset = if forward { 1 } else { ids.len() - 1 };
        Some(ids[(pos + offset) % ids.len()])
    }
    pub(super) fn set_weights(&mut self, path: &[usize], sizes: &[f32]) {
        let sum: f32 = sizes.iter().copied().filter(|s| *s > 0.0).sum();
        if sum <= 0.0 {
            return;
        }
        if let Some(weights) = weights_at_mut(&mut self.tree, path)
            && weights.len() == sizes.len()
        {
            *weights = sizes.iter().map(|s| s.max(0.0) / sum).collect();
        }
    }
    pub(super) fn weight(&self, path: &[usize], child: usize) -> Option<f32> {
        let weights = weights_at(&self.tree, path)?;
        let total: f32 = weights.iter().copied().sum();
        if total <= 0.0 {
            return None;
        }
        weights.get(child).map(|w| w / total)
    }

    pub(super) fn set_extent(&mut self, path: &[usize], extent: f32) {
        if extent.is_finite() && extent > 1.0 {
            self.extents.insert(path.to_vec(), extent);
        }
    }

    fn split_content(&self, path: &[usize], count: usize) -> f32 {
        let extent = self
            .extents
            .get(path)
            .copied()
            .filter(|extent| extent.is_finite() && *extent > 1.0)
            .unwrap_or(DEFAULT_SPLIT_EXTENT);
        (extent - count.saturating_sub(1) as f32).max(1.0)
    }

    fn stretch_target(&self, direction: StretchDirection) -> Option<SplitterTarget> {
        let steps = leaf_steps(&self.tree, self.focused)?;
        let axis = direction.axis();
        let pick = |prefer_own_side: bool| {
            steps.iter().rev().find_map(|step| {
                if step.axis != axis {
                    return None;
                }
                let before = step.index > 0;
                let after = step.index + 1 < step.count;
                let want_before = if prefer_own_side {
                    direction.prefers_before()
                } else {
                    !direction.prefers_before()
                };
                let pair = if want_before {
                    before.then(|| step.index - 1)
                } else {
                    after.then_some(step.index)
                }?;
                Some(SplitterTarget {
                    branch_path: step.branch_path.clone(),
                    pair,
                    move_positive: direction.moves_positive(),
                })
            })
        };
        pick(true).or_else(|| pick(false))
    }

    fn stretch_plan(&self, direction: StretchDirection) -> Option<StretchPlan> {
        let target = self.stretch_target(direction)?;
        let branch = node_at(&self.tree, &target.branch_path)?;
        let SplitNode::Branch {
            axis,
            children,
            weights,
        } = branch
        else {
            return None;
        };
        if weights.len() != children.len() || target.pair + 1 >= children.len() {
            return None;
        }
        let total: f32 = weights.iter().map(|w| w.max(0.0)).sum();
        if !total.is_finite() || total <= 0.0 {
            return None;
        }
        let weights: Vec<f32> = weights.iter().map(|w| w.max(0.0) / total).collect();
        let content = self.split_content(&target.branch_path, children.len());
        let min_a = children[target.pair].min_extent(*axis) / content;
        let min_b = children[target.pair + 1].min_extent(*axis) / content;
        Some(StretchPlan {
            branch_path: target.branch_path,
            pair: target.pair,
            move_positive: target.move_positive,
            weights,
            min_a,
            min_b,
            content,
        })
    }

    pub(super) fn stretch_availability(&self, direction: StretchDirection) -> StretchAvailability {
        let Some(plan) = self.stretch_plan(direction) else {
            return StretchAvailability::Unavailable;
        };
        if plan.delta().is_some() {
            StretchAvailability::Enabled
        } else {
            StretchAvailability::InsufficientSpace
        }
    }

    pub(super) fn stretch_state(&self) -> StretchState {
        StretchState {
            left: self.stretch_availability(StretchDirection::Left),
            right: self.stretch_availability(StretchDirection::Right),
            top: self.stretch_availability(StretchDirection::Top),
            bottom: self.stretch_availability(StretchDirection::Bottom),
        }
    }

    pub(super) fn stretch(&mut self, direction: StretchDirection) -> bool {
        let Some(plan) = self.stretch_plan(direction) else {
            return false;
        };
        let Some(delta) = plan.delta() else {
            return false;
        };
        let Some(weights) = weights_at_mut(&mut self.tree, &plan.branch_path) else {
            return false;
        };
        if weights.len() != plan.weights.len() {
            return false;
        }
        let mut next = plan.weights.clone();
        if plan.move_positive {
            next[plan.pair] += delta;
            next[plan.pair + 1] -= delta;
        } else {
            next[plan.pair] -= delta;
            next[plan.pair + 1] += delta;
        }
        let total: f32 = next.iter().map(|w| w.max(0.0)).sum();
        if !total.is_finite() || total <= 0.0 {
            return false;
        }
        *weights = next.into_iter().map(|w| w.max(0.0) / total).collect();
        true
    }
}

/// Position, in a group's stored order, where a newly opened unpinned tab
/// should be inserted to sit after the active tab without crossing into the
/// pinned section. `None` means append at the end.
fn insertion_position(
    order: &[usize],
    active: Option<usize>,
    files: &[FileEntry],
) -> Option<usize> {
    let active = active?;
    let active_pos = order.iter().position(|&index| index == active)?;
    let pinned = |index: usize| files.get(index).is_some_and(|file| file.pinned);
    let pinned_end = order.iter().rposition(|&index| pinned(index));
    if pinned(active) {
        pinned_end.map(|pos| pos + 1)
    } else {
        let after_active = active_pos + 1;
        Some(match pinned_end {
            Some(pos) => after_active.max(pos + 1),
            None => after_active,
        })
    }
}

impl IdeState {
    /// Mirror the focused group's mutable state into its tree leaf.
    pub(super) fn sync_focused_group(&mut self) {
        let id = self.groups.focused;
        if let Some(group) = self.groups.group_mut(id) {
            group.active = self.active_file_index;
            group.cursor = (self.cursor_line, self.cursor_column);
            group.diagnostics = self.diagnostics.clone();
            group.folds = self.folding_ranges.clone();
        }
        if self.groups.has_group(GroupId::SPLIT) {
            self.split_file_index = self.groups.group(GroupId::SPLIT).and_then(|g| g.active);
        }
    }
    fn load_group_state(&mut self, id: GroupId) {
        let Some(group) = self.groups.group(id).cloned() else {
            return;
        };
        self.active_file_index = group.active;
        self.cursor_line = group.cursor.0;
        self.cursor_column = group.cursor.1;
        self.editor_cursor_line = group.cursor.0.saturating_add(1).max(1);
        self.editor_cursor_col = group.cursor.1.saturating_add(1).max(1);
        self.diagnostics = group.diagnostics;
        self.folding_ranges = group.folds;
        if id == GroupId::SPLIT {
            self.split_file_index = group.active;
        }
    }
    pub(super) fn reconcile_split_mode(&mut self) {
        self.split_mode = self.groups.root_axis().map(SplitAxis::direction);
        self.split_file_index = if self.groups.has_group(GroupId::SPLIT) {
            self.groups.group(GroupId::SPLIT).and_then(|g| g.active)
        } else {
            None
        };
    }
    /// Toggle the orientation of the current split layer while keeping group
    /// identity, tabs, cursors, focus and split weights intact.
    pub(super) fn toggle_split_orientation(&mut self) -> bool {
        if !self.groups.toggle_orientation() {
            return false;
        }
        self.reconcile_split_mode();
        true
    }
    pub(super) fn remember_tab_line(&mut self) {
        if let Some(file) = self.active_file_index.and_then(|i| self.files.get(i))
            && super::format::is_text(&file.full_path)
        {
            let cursor = self.editor_cursor_line.max(1);
            let id = self.groups.focused;
            if let Some(group) = self.groups.group_mut(id) {
                group.last_lines.insert(file.full_path.clone(), cursor);
            }
        }
    }
    pub(super) fn tab_line(&self, index: usize, group: impl Into<GroupId>) -> Option<u32> {
        let id = group.into();
        let f = self.files.get(index)?;
        if !self.groups.contains(id, index)
            || !self.open_tabs.contains(&index)
            || !super::format::is_text(&f.full_path)
        {
            return None;
        }
        if self.pane_index(id) == Some(index) {
            return if self.groups.focused == id {
                Some(self.editor_cursor_line.max(1))
            } else {
                Some(self.groups.group(id)?.cursor.0.saturating_add(1))
            };
        }
        self.groups
            .group(id)
            .and_then(|g| g.last_lines.get(&f.full_path))
            .copied()
    }
    pub(super) fn primary_cursor(&self) -> (u32, u32) {
        let group = self.groups.group(GroupId::PRIMARY);
        let cursor = match group {
            Some(g) if self.groups.focused != GroupId::PRIMARY => g.cursor,
            _ => (self.cursor_line, self.cursor_column),
        };
        (cursor.0.saturating_add(1), cursor.1.saturating_add(1))
    }
    pub(super) fn pane_index(&self, group: impl Into<GroupId>) -> Option<usize> {
        let id = group.into();
        if id == self.groups.focused {
            self.active_file_index
        } else {
            let active = self.groups.group(id).and_then(|g| g.active);
            if id == GroupId::SPLIT && active.is_none() {
                self.split_file_index
            } else {
                active
            }
        }
    }
    pub(super) fn group_tabs(&self, group: impl Into<GroupId>) -> Vec<usize> {
        let id = group.into();
        let mut tabs: Vec<usize> = if id.is_primary() {
            self.open_tabs
                .iter()
                .copied()
                .filter(|i| !self.groups.primary_excluded.contains(i))
                .collect()
        } else {
            self.groups
                .group(id)
                .map(|g| {
                    g.tabs
                        .iter()
                        .copied()
                        .filter(|i| self.open_tabs.contains(i))
                        .collect()
                })
                .unwrap_or_default()
        };
        tabs.retain(|i| *i < self.files.len());
        if self.preferences.editor_options.editor_tabs.alphabetical {
            tabs.sort_by_cached_key(|&i| {
                self.files
                    .get(i)
                    .map(|f| (!f.pinned, f.display_name.to_lowercase()))
            });
        }
        tabs
    }
    /// Add a tab to `group`, placing a newly added tab according to the
    /// configured insertion policy. Existing memberships are never reordered.
    pub(super) fn join_group(&mut self, index: usize, group: impl Into<GroupId>) {
        self.join_group_with_policy(index, group.into(), true);
    }

    /// Add a tab to `group` at the end regardless of insertion preferences.
    /// Used when restoring saved order or moving tabs whose destination is
    /// decided explicitly by the caller.
    pub(super) fn join_group_appended(&mut self, index: usize, group: impl Into<GroupId>) {
        self.join_group_with_policy(index, group.into(), false);
    }

    fn join_group_with_policy(&mut self, index: usize, id: GroupId, use_policy: bool) {
        let policy = if use_policy {
            self.preferences.editor_options.editor_tabs.insertion
        } else {
            TabInsertion::End
        };
        if id.is_primary() {
            let was_open = self.open_tabs.contains(&index);
            let was_visible = was_open && !self.groups.primary_excluded.contains(&index);
            self.groups.primary_excluded.remove(&index);
            if was_visible {
                return;
            }
            if was_open && policy != TabInsertion::NextToCurrent {
                return;
            }
            let visible: Vec<usize> = self
                .open_tabs
                .iter()
                .copied()
                .filter(|&i| i != index && !self.groups.primary_excluded.contains(&i))
                .collect();
            let position = if policy == TabInsertion::NextToCurrent {
                let active = self.pane_index(GroupId::PRIMARY).filter(|&i| i != index);
                insertion_position(&visible, active, &self.files)
            } else {
                None
            };
            if was_open {
                self.open_tabs.retain(|&i| i != index);
            }
            match position {
                Some(pos) if pos < visible.len() => {
                    let anchor = visible[pos];
                    let open_pos = self
                        .open_tabs
                        .iter()
                        .position(|&i| i == anchor)
                        .unwrap_or(self.open_tabs.len());
                    self.open_tabs.insert(open_pos, index);
                }
                _ => self.open_tabs.push(index),
            }
            return;
        }
        if !self.groups.has_group(id) {
            return;
        }
        let active = self.pane_index(id).filter(|&i| i != index);
        if !self.open_tabs.contains(&index) {
            let position = if policy == TabInsertion::NextToCurrent {
                insertion_position(&self.open_tabs, active, &self.files)
            } else {
                None
            };
            match position {
                Some(pos) if pos < self.open_tabs.len() => self.open_tabs.insert(pos, index),
                _ => self.open_tabs.push(index),
            }
            self.groups.primary_excluded.insert(index);
        }
        let already_member = self
            .groups
            .group(id)
            .is_some_and(|group| group.tabs.contains(&index));
        if already_member {
            return;
        }
        let position = if policy == TabInsertion::NextToCurrent {
            let tabs = self
                .groups
                .group(id)
                .map(|group| group.tabs.as_slice())
                .unwrap_or_default();
            insertion_position(tabs, active, &self.files)
        } else {
            None
        };
        if let Some(group) = self.groups.group_mut(id) {
            match position {
                Some(pos) if pos < group.tabs.len() => group.tabs.insert(pos, index),
                _ => group.tabs.push(index),
            }
        }
    }
    pub(super) fn set_group_active(&mut self, group: GroupId, active: Option<usize>) {
        if group == self.groups.focused {
            self.active_file_index = active;
        }
        if group == GroupId::SPLIT {
            self.split_file_index = active;
        }
        if let Some(g) = self.groups.group_mut(group)
            && g.active != active
        {
            g.active = active;
            g.cursor = (0, 0);
            g.diagnostics.clear();
            g.folds.clear();
        }
    }
    pub(super) fn promote(&mut self, index: usize) {
        for group in self.all_groups_mut() {
            if group.preview == Some(index) {
                group.preview = None;
            }
        }
    }
    pub(super) fn all_groups_mut(&mut self) -> Vec<&mut EditorGroup> {
        fn collect<'a>(node: &'a mut SplitNode, out: &mut Vec<&'a mut EditorGroup>) {
            match node {
                SplitNode::Leaf(group) => out.push(group),
                SplitNode::Branch { children, .. } => {
                    for child in children {
                        collect(child, out);
                    }
                }
            }
        }
        let mut out = Vec::new();
        collect(&mut self.groups.tree, &mut out);
        out
    }
    #[cfg(test)]
    pub(super) fn set_companion(&mut self, index: Option<usize>) {
        if index.is_none() || self.split_file_index != index {
            self.set_group_active(GroupId::SPLIT, index);
            if let Some(group) = self.groups.group_mut(GroupId::SPLIT) {
                group.cursor = (0, 0);
                group.diagnostics.clear();
                group.folds.clear();
            }
        }
    }
    /// Remove every split and move secondary tabs back into the primary group.
    pub(super) fn unsplit(&mut self) {
        self.sync_focused_group();
        let active = self
            .active_file_index
            .filter(|i| self.open_tabs.contains(i))
            .or_else(|| self.open_tabs.first().copied());
        let cursor = (self.cursor_line, self.cursor_column);
        let diagnostics = self.diagnostics.clone();
        let folds = self.folding_ranges.clone();
        let closed = std::mem::take(&mut self.groups.closed);
        self.groups = Groups {
            closed,
            presentation: std::mem::take(&mut self.groups.presentation),
            ..Default::default()
        };
        self.active_file_index = active;
        if let Some(group) = self.groups.group_mut(GroupId::PRIMARY) {
            group.active = active;
            group.cursor = cursor;
            group.diagnostics = diagnostics;
            group.folds = folds;
        }
        self.split_mode = None;
        self.split_ratio = None;
        self.split_file_index = None;
    }
    /// Close one split adjacent to the focused group, merging its tabs into a
    /// surviving neighbor. A focused secondary group closes itself; a focused
    /// primary group closes only its nearest visual neighbor so the scope never
    /// expands to every split group.
    pub(super) fn close_adjacent_split(&mut self) -> bool {
        let focused = self.groups.focused;
        let target = if focused.is_primary() {
            self.groups.adjacent_group(focused, true)
        } else {
            Some(focused)
        };
        target.is_some_and(|id| self.close_group_transfer(id))
    }
    /// Restore a single editor group by merging every split back into the
    /// primary group while keeping the focused document and cursor active.
    pub(super) fn unsplit_all(&mut self) -> bool {
        if self.groups.leaf_count() <= 1 {
            return false;
        }
        self.unsplit();
        true
    }
    /// Close one group and merge its tabs into a surviving neighbor.
    pub(super) fn close_group_transfer(&mut self, id: GroupId) -> bool {
        if self.groups.leaf_count() <= 1 || !self.groups.has_group(id) {
            return false;
        }
        if self.groups.maximized == Some(id) {
            self.groups.maximized = None;
        }
        self.sync_focused_group();
        let old_active = self.active_file_index;
        let old_diagnostics = self.diagnostics.clone();
        let old_folds = self.folding_ranges.clone();
        let removed_tabs: Vec<usize> = if id.is_primary() {
            self.open_tabs
                .iter()
                .copied()
                .filter(|i| !self.groups.primary_excluded.contains(i))
                .collect()
        } else {
            self.groups
                .group(id)
                .map(|g| g.tabs.clone())
                .unwrap_or_default()
        };
        let preferred = sibling_leaf(&self.groups.tree, id);
        if self.groups.remove_group(id).is_none() {
            return false;
        }
        let destination = preferred
            .filter(|&group| self.groups.has_group(group))
            .or_else(|| {
                self.groups
                    .has_group(GroupId::PRIMARY)
                    .then_some(GroupId::PRIMARY)
            })
            .or_else(|| self.groups.group_ids().first().copied());
        let Some(destination) = destination else {
            return false;
        };
        if id.is_primary() {
            // The surviving destination becomes the new primary group. Its
            // own tabs stay visible; original primary tabs are visible
            // automatically unless another sibling still excludes them.
            let own_tabs: Vec<usize> = self
                .groups
                .group(destination)
                .map(|g| g.tabs.clone())
                .unwrap_or_default();
            for index in own_tabs.into_iter().chain(removed_tabs) {
                self.groups.primary_excluded.remove(&index);
            }
            if self.groups.focused == id {
                self.groups.focused = destination;
            }
            self.groups.rekey_group(destination, GroupId::PRIMARY);
            // Leaf tabs are implicit for the primary group now.
            if let Some(group) = self.groups.group_mut(GroupId::PRIMARY) {
                group.tabs.clear();
            }
            if self.groups.focused == GroupId::PRIMARY {
                self.load_group_state(GroupId::PRIMARY);
            }
        } else if destination.is_primary() {
            for index in removed_tabs {
                self.groups.primary_excluded.remove(&index);
            }
            if self.groups.focused == id {
                self.groups.focused = GroupId::PRIMARY;
                self.load_group_state(GroupId::PRIMARY);
            }
        } else {
            if let Some(group) = self.groups.group_mut(destination) {
                for index in removed_tabs {
                    if !group.tabs.contains(&index) {
                        group.tabs.push(index);
                    }
                }
            }
            if self.groups.focused == id {
                self.groups.focused = destination;
                self.load_group_state(destination);
            }
        }
        let focused = self.groups.focused;
        if self.active_file_index.is_none()
            && let Some(previous) = old_active
            && self.groups.contains(focused, previous)
        {
            self.active_file_index = Some(previous);
            if let Some(group) = self.groups.group_mut(focused) {
                group.active = Some(previous);
            }
        }
        let same_active = self.active_file_index == old_active && self.active_file_index.is_some();
        if same_active {
            self.diagnostics = old_diagnostics.clone();
            self.folding_ranges = old_folds.clone();
            if let Some(group) = self.groups.group_mut(focused) {
                group.diagnostics = old_diagnostics;
                group.folds = old_folds;
            }
        }
        if self.groups.leaf_count() <= 1
            || self
                .groups
                .maximized
                .is_some_and(|max| !self.groups.has_group(max) || self.groups.focused != max)
        {
            self.groups.maximized = None;
        }
        self.reconcile_split_mode();
        if self.active_file_index != old_active {
            self.outline.clear();
            super::lsp::schedule_active_analysis(&app_services(), self);
        }
        true
    }
    pub(super) fn change_group(&mut self, group: impl Into<GroupId>) {
        let target = group.into();
        if !self.groups.has_group(target) {
            return;
        }
        if self.groups.focused == target {
            return;
        }
        if self.groups.maximized.is_some_and(|max| max != target) {
            self.groups.maximized = None;
        }
        self.sync_focused_group();
        let previous = self.active_file_index;
        let previous_path = previous.and_then(|i| self.files.get(i).map(|f| f.full_path.clone()));
        let previous_diagnostics = self.diagnostics.clone();
        let previous_folds = self.folding_ranges.clone();
        if self
            .groups
            .group(target)
            .is_some_and(|group| group.active.is_none())
        {
            let fallback = self.group_tabs(target).first().copied();
            if let Some(group) = self.groups.group_mut(target) {
                group.active = fallback;
            }
        }
        self.groups.focused = target;
        self.load_group_state(target);
        let same_document = self.active_file_index.is_some() && self.active_file_index == previous;
        if !same_document && let Some(path) = previous_path {
            self.navigation.visit_tab(&path);
        }
        if same_document {
            // Both groups show the same document; the focused analysis state
            // remains authoritative until the next edit or selection.
            self.diagnostics = previous_diagnostics.clone();
            self.folding_ranges = previous_folds.clone();
            if let Some(group) = self.groups.group_mut(target) {
                group.diagnostics = previous_diagnostics;
                group.folds = previous_folds;
            }
        }
        self.reconcile_split_mode();
        if !same_document {
            self.outline.clear();
            super::lsp::schedule_active_analysis(&app_services(), self);
        }
        self.pending_jump = None;
        self.signature_help = None;
        self.showing_actions = false;
        self.code_actions.clear();
        self.navigation.arriving = true;
        if let Some(path) = self
            .active_file_index
            .and_then(|index| self.files.get(index))
            .map(|file| file.full_path.clone())
        {
            self.navigation.visit_file(&path);
        }
        super::project::reveal_active_ancestors(self);
    }

    pub(super) fn stretch_focused(&mut self, direction: StretchDirection) -> bool {
        let changed = self.groups.stretch(direction);
        if changed
            && let Some(weights) = weights_at(&self.groups.tree, &[])
            && weights.len() == 2
        {
            let total = weights[0].max(0.0) + weights[1].max(0.0);
            if total > 0.0 {
                self.split_ratio = Some(weights[0].max(0.0) / total);
            }
        }
        changed
    }
}

pub(crate) fn set_split_extent(path: &[usize], extent: f32) {
    if !extent.is_finite() || extent <= 1.0 {
        return;
    }
    let changed = state().with_untracked(|s| {
        s.groups
            .extents
            .get(path)
            .is_none_or(|old| (*old - extent).abs() > 0.01)
    });
    if changed {
        state().update(|s| s.groups.set_extent(path, extent));
    }
}

pub(crate) fn stretch_state() -> StretchState {
    state().with(|s| s.groups.stretch_state())
}

pub(crate) fn can_stretch_focused(direction: StretchDirection) -> bool {
    state().with(|s| s.groups.stretch_availability(direction).enabled())
}

pub(crate) fn stretch_focused(direction: StretchDirection) -> bool {
    let mut changed = false;
    state().update(|s| changed = s.stretch_focused(direction));
    changed
}

#[cfg(test)]
pub(crate) fn rotate_root_split_for_test() {
    state().update(|s| {
        if let SplitNode::Branch { axis, .. } = &mut s.groups.tree {
            *axis = match *axis {
                SplitAxis::Horizontal => SplitAxis::Vertical,
                SplitAxis::Vertical => SplitAxis::Horizontal,
            };
        }
        s.reconcile_split_mode();
    });
}

pub(crate) fn pane_file_index(group: impl Into<GroupId>) -> Option<usize> {
    state().with(|s| s.pane_index(group))
}
pub(crate) fn group_tabs(group: impl Into<GroupId>) -> Vec<usize> {
    state().with(|s| s.group_tabs(group))
}
pub(crate) fn split_focused() -> bool {
    state().with(|s| !s.groups.focused.is_primary())
}
pub(crate) fn focused_group() -> GroupId {
    state().with(|s| s.groups.focused)
}
pub(crate) fn focus_group(group: impl Into<GroupId>) {
    let id = group.into();
    if state().with_untracked(|s| s.groups.has_group(id) && s.groups.focused != id) {
        state().update(|s| s.change_group(id));
    }
}
pub(crate) fn can_cycle_groups() -> bool {
    state().with(|s| s.groups.leaf_count() > 1)
}
pub(crate) fn adjacent_group(forward: bool) -> Option<GroupId> {
    state().with(|s| s.groups.adjacent_group(s.groups.focused, forward))
}
/// Move focus to the next or previous editor group in visual order, wrapping
/// at the ends. The destination editor receives keyboard focus without
/// reopening files or moving tabs.
pub(crate) fn focus_adjacent_group(forward: bool) -> bool {
    let Some(target) = adjacent_group(forward) else {
        return false;
    };
    state().update(|s| s.change_group(target));
    crate::projects::after_render(move || {
        crate::plugins::EditorTarget::from_group(target).focus_source();
    });
    true
}
pub(crate) fn cycle_group(forward: bool) -> bool {
    focus_adjacent_group(forward)
}
pub(crate) fn focus_next_group() {
    let _ = cycle_group(true);
}
pub(crate) fn focus_previous_group() {
    let _ = cycle_group(false);
}
pub(crate) fn focused_file_diagnostics() -> Vec<Diagnostic> {
    active_file_diagnostics()
}
pub(crate) fn pane_diagnostics(group: impl Into<GroupId>) -> Vec<Diagnostic> {
    let id = group.into();
    state().with(|s| {
        let Some(f) = s.pane_index(id).and_then(|i| s.files.get(i)) else {
            return Vec::new();
        };
        let same_as_focused = id == s.groups.focused
            || (s.pane_index(id).is_some() && s.pane_index(id) == s.pane_index(s.groups.focused));
        let local = if same_as_focused {
            &s.diagnostics
        } else if let Some(g) = s.groups.group(id) {
            &g.diagnostics
        } else {
            return Vec::new();
        };
        s.native_diagnostics
            .iter()
            .chain(local)
            .filter(|d| d.file == f.full_path || d.file.ends_with(f.path.as_str()))
            .cloned()
            .collect()
    })
}
pub(crate) fn pane_folds(group: impl Into<GroupId>) -> Vec<FoldingRange> {
    let id = group.into();
    state().with(|s| {
        let same_as_focused = id == s.groups.focused
            || (s.pane_index(id).is_some() && s.pane_index(id) == s.pane_index(s.groups.focused));
        if same_as_focused {
            s.folding_ranges.clone()
        } else {
            s.groups
                .group(id)
                .map(|g| g.folds.clone())
                .unwrap_or_default()
        }
    })
}

pub(crate) fn preview_tab(group: impl Into<GroupId>, index: usize) -> bool {
    let id = group.into();
    state().with(|s| {
        s.preferences.editor_options.editor_tabs.preview
            && s.groups.group(id).and_then(|g| g.preview) == Some(index)
            && s.files.get(index).is_some_and(|f| !f.pinned && !f.dirty)
    })
}
pub(crate) fn keep_tab(group: impl Into<GroupId>, index: usize) {
    let id = group.into();
    state().update(|s| {
        if let Some(group) = s.groups.group_mut(id)
            && group.preview == Some(index)
        {
            group.preview = None;
        }
    });
}

pub(crate) fn preview_file(index: usize) {
    if !editor_pref(|p| p.editor_options.editor_tabs.preview) {
        select_file(index);
        return;
    }
    let group = focused_group();
    let old = state().with_untracked(|s| s.groups.group(group).and_then(|g| g.preview));
    if group_tabs(group).contains(&index) {
        select_file(index);
        return;
    }
    select_file(index);
    if active_file_index() != Some(index) {
        return;
    }
    if let Some(prev) = old
        && prev != index
        && preview_tab(group, prev)
    {
        super::editor::discard_preview(prev);
    }
    state().update(|s| {
        if let Some(g) = s.groups.group_mut(group) {
            g.preview = Some(index);
        }
    });
}
pub(crate) fn can_reopen_tab() -> bool {
    state().with(|s| {
        s.groups
            .closed
            .iter()
            .any(|p| s.files.iter().any(|f| &f.full_path == p))
    })
}
pub(crate) fn reopen_tab() {
    let mut file = None;
    state().update(|s| {
        while let Some(path) = s.groups.closed.pop() {
            if let Some(i) = s.files.iter().position(|f| f.full_path == path) {
                file = Some(i);
                break;
            }
        }
    });
    if let Some(idx) = file {
        crate::editor::activate_file(idx);
    }
}

pub(crate) fn layout_shape() -> LayoutNode {
    state().with(|s| s.groups.layout_shape())
}
/// Whether the focused editor group is temporarily maximized.
pub fn editor_group_maximized() -> bool {
    state().with(|s| s.groups.is_maximized())
}
pub(crate) fn can_toggle_editor_maximize() -> bool {
    state().with(|s| s.groups.can_toggle_maximized())
}
/// Maximize the focused editor group or restore the split layout.
pub fn toggle_editor_maximize() {
    state().update(|s| {
        s.groups.toggle_maximized();
    });
}
pub(crate) fn group_ids() -> Vec<GroupId> {
    state().with(|s| s.groups.group_ids())
}
pub(crate) fn set_split_weights(path: &[usize], sizes: &[f32]) {
    state().update(|s| {
        s.groups.set_weights(path, sizes);
        if path.is_empty() && sizes.len() == 2 && sizes[0] > 0.0 && sizes[1] > 0.0 {
            s.split_ratio = Some(sizes[0] / (sizes[0] + sizes[1]));
        }
    });
}
pub(crate) fn split_weight(path: &[usize], child: usize, fallback: f32) -> f32 {
    state().with(|s| s.groups.weight(path, child).unwrap_or(fallback))
}

pub(crate) fn tab_title(index: usize) -> SharedString {
    state().with(|s| {
        let Some(file) = s.files.get(index) else {
            return SharedString::default();
        };
        let options = s.preferences.editor_options.editor_tabs;
        let peers = s
            .open_tabs
            .iter()
            .filter(|&&i| i != index)
            .filter_map(|&i| s.files.get(i))
            .filter(|f| options.parent_on_duplicate && f.display_name == file.display_name);
        let path = file.path.as_str();
        let mut start = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
        for other in peers {
            while start > 0
                && other
                    .path
                    .as_str()
                    .strip_suffix(&path[start..])
                    .is_some_and(|prefix| prefix.is_empty() || prefix.ends_with(['/', '\\']))
            {
                start = path[..start - 1].rfind(['/', '\\']).map_or(0, |i| i + 1);
            }
        }
        let mut title = path[start..].to_owned();
        if !options.extensions
            && let Some(ext) = file.full_path.extension().and_then(|v| v.to_str())
            && let Some(stem) = title.strip_suffix(&format!(".{ext}"))
        {
            title.truncate(stem.len());
        }
        title.into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> IdeState {
        IdeState {
            files: ["A.ets", "B.ets", "image.png", "C.ets"]
                .into_iter()
                .map(|name| FileEntry {
                    full_path: name.into(),
                    path: name.into(),
                    display_name: name.into(),
                    language: LanguageId::ArkTs,
                    content: Some("text".into()),
                    dirty: false,
                    pinned: false,
                })
                .collect(),
            open_tabs: vec![0, 1, 2, 3],
            active_file_index: Some(0),
            editor_cursor_line: 25,
            ..Default::default()
        }
    }

    #[test]
    fn path_and_line_is_specific_to_the_clicked_group_and_never_moves_focus() {
        let mut s = seeded();
        assert_eq!(s.tab_line(0, false), Some(25));
        assert_eq!(s.tab_line(1, false), None);
        s.remember_tab_line();
        s.active_file_index = Some(1);
        s.editor_cursor_line = 7;
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        assert_eq!(split, GroupId::SPLIT);
        s.join_group(0, split);
        s.pane_index(split);
        if let Some(g) = s.groups.group_mut(split) {
            g.active = Some(0);
            g.cursor = (40, 3);
        }
        assert_eq!(s.tab_line(0, false), Some(25));
        assert_eq!(s.tab_line(0, true), Some(41));
        assert_eq!(s.tab_line(1, true), None);
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!(s.editor_cursor_line, 7);
        assert_eq!(s.groups.group(split).unwrap().cursor, (40, 3));
    }

    #[test]
    fn replacing_the_companion_clears_only_its_document_state() {
        let mut s = IdeState::default();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.set_group_active(GroupId::SPLIT, Some(1));
        if let Some(g) = s.groups.group_mut(split) {
            g.cursor = (3, 2);
            g.folds.push(FoldingRange {
                start_line: 2,
                end_line: 6,
                kind: None,
            });
            g.diagnostics.push(Diagnostic {
                file: "old.ets".into(),
                line: 2,
                column: 0,
                severity: DiagnosticSeverity::Error,
                message: "old".into(),
                code: None,
                range: None,
            });
        }
        s.set_companion(Some(1));
        let g = s.groups.group(split).unwrap();
        assert_eq!(g.cursor, (3, 2));
        assert_eq!(g.folds.len(), 1);
        assert_eq!(g.diagnostics.len(), 1);
        s.set_companion(Some(2));
        let g = s.groups.group(split).unwrap();
        assert_eq!(g.cursor, (0, 0));
        assert!(g.folds.is_empty());
        assert!(g.diagnostics.is_empty());
    }

    #[test]
    fn recursive_splits_create_three_way_nested_layouts_and_merge_on_close() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        assert_eq!(s.groups.leaf_count(), 3);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, right, down]);
        assert!(matches!(s.groups.root_axis(), Some(SplitAxis::Horizontal)));
        s.join_group(1, right);
        s.join_group(2, down);
        assert!(s.groups.contains(right, 1));
        assert!(s.groups.contains(down, 2));
        assert!(s.close_group_transfer(down));
        assert_eq!(s.groups.leaf_count(), 2);
        assert!(!s.groups.has_group(down));
        assert!(s.open_tabs.contains(&2));
        assert!(s.groups.contains(right, 2));
        // Closing the primary group re-keys the survivor and never drops tabs.
        assert!(s.close_group_transfer(GroupId::PRIMARY));
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY]);
        assert!(s.groups.contains(GroupId::PRIMARY, 1));
        assert!(s.groups.contains(GroupId::PRIMARY, 2));
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
    }

    #[test]
    fn equal_weights_stay_normalized_when_one_branch_is_resized() {
        let mut s = IdeState::default();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Down)
            .unwrap();
        assert!(split == GroupId::SPLIT);
        s.groups.set_weights(&[], &[3.0, 1.0]);
        assert!((s.groups.weight(&[], 0).unwrap() - 0.75).abs() < 1e-6);
        assert!((s.groups.weight(&[], 1).unwrap() - 0.25).abs() < 1e-6);
    }

    #[test]
    fn toggling_orientation_rotates_two_group_split_and_preserves_group_state() {
        let mut s = seeded();
        assert!(!s.groups.can_toggle_orientation());
        assert!(!s.toggle_split_orientation());
        assert_eq!(s.groups.root_axis(), None);

        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        assert_eq!(split, GroupId::SPLIT);
        s.join_group(1, split);
        s.groups.focused = split;
        s.groups.set_weights(&[], &[0.7, 0.3]);
        if let Some(group) = s.groups.group_mut(GroupId::PRIMARY) {
            group.active = Some(0);
            group.cursor = (4, 2);
        }
        if let Some(group) = s.groups.group_mut(split) {
            group.active = Some(1);
            group.cursor = (12, 7);
        }
        s.active_file_index = Some(1);
        s.cursor_line = 12;
        s.cursor_column = 7;
        assert!(s.groups.can_toggle_orientation());
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Horizontal));

        assert!(s.toggle_split_orientation());
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, split]);
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Vertical));
        assert_eq!(s.split_mode, Some(SplitDirection::Down));
        assert_eq!(s.groups.focused, split);
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!((s.cursor_line, s.cursor_column), (12, 7));
        let primary = s.groups.group(GroupId::PRIMARY).unwrap();
        assert_eq!((primary.active, primary.cursor), (Some(0), (4, 2)));
        let secondary = s.groups.group(split).unwrap();
        assert_eq!((secondary.active, secondary.cursor), (Some(1), (12, 7)));
        assert_eq!(secondary.tabs, vec![1]);
        assert!((s.groups.weight(&[], 0).unwrap() - 0.7).abs() < 1e-6);
        assert!((s.groups.weight(&[], 1).unwrap() - 0.3).abs() < 1e-6);

        assert!(s.toggle_split_orientation());
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, split]);
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Horizontal));
        assert_eq!(s.split_mode, Some(SplitDirection::Right));
        assert_eq!(s.groups.focused, split);
        assert_eq!(s.groups.group(GroupId::PRIMARY).unwrap().cursor, (4, 2));
        assert_eq!(s.groups.group(split).unwrap().cursor, (12, 7));
        assert_eq!(s.groups.group(split).unwrap().tabs, vec![1]);
    }

    #[test]
    fn nested_orientation_toggles_only_the_current_split_layer() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        s.join_group(1, right);
        s.join_group(2, down);
        s.groups.focused = down;
        if let Some(group) = s.groups.group_mut(down) {
            group.active = Some(2);
            group.cursor = (9, 3);
        }
        let nested_horizontal = LayoutNode::Branch {
            axis: SplitAxis::Horizontal,
            children: vec![
                LayoutNode::Leaf(GroupId::PRIMARY),
                LayoutNode::Branch {
                    axis: SplitAxis::Horizontal,
                    children: vec![LayoutNode::Leaf(right), LayoutNode::Leaf(down)],
                },
            ],
        };
        let nested_vertical = LayoutNode::Branch {
            axis: SplitAxis::Horizontal,
            children: vec![
                LayoutNode::Leaf(GroupId::PRIMARY),
                LayoutNode::Branch {
                    axis: SplitAxis::Vertical,
                    children: vec![LayoutNode::Leaf(right), LayoutNode::Leaf(down)],
                },
            ],
        };
        assert_eq!(s.groups.layout_shape(), nested_vertical);

        // Toggling with focus inside the nested branch rotates only that
        // branch; the root stays horizontal and every group survives.
        assert!(s.toggle_split_orientation());
        assert_eq!(s.groups.layout_shape(), nested_horizontal);
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Horizontal));
        assert_eq!(s.split_mode, Some(SplitDirection::Right));
        assert_eq!(s.groups.leaf_count(), 3);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, right, down]);
        assert_eq!(s.groups.focused, down);
        assert_eq!(s.groups.group(down).unwrap().cursor, (9, 3));
        assert!(s.groups.contains(right, 1));
        assert!(s.groups.contains(down, 2));

        // Focusing another leaf in the same nested layer rotates it back.
        s.groups.focused = right;
        assert!(s.toggle_split_orientation());
        assert_eq!(s.groups.layout_shape(), nested_vertical);

        // Focusing the primary leaf toggles only the root layer and leaves
        // the nested vertical branch untouched.
        s.groups.focused = GroupId::PRIMARY;
        assert!(s.toggle_split_orientation());
        assert_eq!(
            s.groups.layout_shape(),
            LayoutNode::Branch {
                axis: SplitAxis::Vertical,
                children: vec![
                    LayoutNode::Leaf(GroupId::PRIMARY),
                    LayoutNode::Branch {
                        axis: SplitAxis::Vertical,
                        children: vec![LayoutNode::Leaf(right), LayoutNode::Leaf(down)],
                    },
                ],
            }
        );
        assert_eq!(s.split_mode, Some(SplitDirection::Down));
        assert_eq!(s.groups.leaf_count(), 3);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, right, down]);
        assert_eq!(s.groups.group(down).unwrap().cursor, (9, 3));

        assert!(s.toggle_split_orientation());
        assert_eq!(s.groups.layout_shape(), nested_vertical);
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Horizontal));
    }

    #[test]
    fn orthogonal_splits_wrap_nested_leaves_without_reordering_siblings() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        let third = s.groups.split_group(down, SplitDirection::Right).unwrap();
        assert_eq!(s.groups.leaf_count(), 4);
        assert_eq!(
            s.groups.group_ids(),
            vec![GroupId::PRIMARY, right, down, third]
        );
        // Root stays horizontal; right sits above a horizontal split of the
        // nested vertical branch.
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Horizontal));
        let LayoutNode::Branch {
            axis: SplitAxis::Horizontal,
            children,
        } = s.groups.layout_shape()
        else {
            panic!("root must stay a horizontal branch");
        };
        assert_eq!(children.len(), 2);
        assert!(matches!(&children[0], LayoutNode::Leaf(id) if *id == GroupId::PRIMARY));
        let LayoutNode::Branch {
            axis: SplitAxis::Vertical,
            children: nested,
        } = &children[1]
        else {
            panic!("right side must be a vertical branch");
        };
        assert_eq!(nested.len(), 2);
        assert!(matches!(&nested[0], LayoutNode::Leaf(id) if *id == right));
        let LayoutNode::Branch {
            axis: SplitAxis::Horizontal,
            children: tail,
        } = &nested[1]
        else {
            panic!("bottom must keep its own horizontal split");
        };
        assert_eq!(tail.len(), 2);
        assert!(matches!(&tail[0], LayoutNode::Leaf(id) if *id == down));
        assert!(matches!(&tail[1], LayoutNode::Leaf(id) if *id == third));
        s.groups.set_weights(&[1], &[1.0, 3.0]);
        assert!((s.groups.weight(&[1], 0).unwrap() - 0.25).abs() < 1e-6);
        assert!((s.groups.weight(&[1], 1).unwrap() - 0.75).abs() < 1e-6);
        s.groups.set_weights(&[1, 1], &[2.0, 2.0]);
        assert!((s.groups.weight(&[1, 1], 0).unwrap() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn closing_primary_promotes_its_neighbor_and_keeps_every_visible_tab() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        s.join_group(1, right);
        s.join_group(2, down);
        assert!(s.close_group_transfer(GroupId::PRIMARY));
        assert_eq!(s.groups.leaf_count(), 2);
        assert!(s.groups.has_group(GroupId::PRIMARY));
        assert!(!s.groups.has_group(right));
        assert!(s.groups.has_group(down));
        for index in [0, 1, 2, 3] {
            assert!(s.groups.contains(GroupId::PRIMARY, index));
        }
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
        assert!(s.groups.contains(down, 2));
        assert_eq!(s.groups.root_axis(), Some(SplitAxis::Vertical));
    }

    fn insertion_state(names: &[(&str, bool)], open_tabs: &[usize], active: usize) -> IdeState {
        let files = names
            .iter()
            .map(|&(name, pinned)| FileEntry {
                full_path: name.into(),
                path: name.to_owned().into(),
                display_name: name.to_owned().into(),
                language: LanguageId::ArkTs,
                content: Some("text".into()),
                dirty: false,
                pinned,
            })
            .collect();
        let mut s = IdeState {
            files,
            open_tabs: open_tabs.to_vec(),
            active_file_index: Some(active),
            ..Default::default()
        };
        if let Some(group) = s.groups.group_mut(GroupId::PRIMARY) {
            group.active = Some(active);
        }
        s
    }

    fn split_with_tabs(s: &mut IdeState, active: usize) -> GroupId {
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        for index in 0..3 {
            s.join_group_appended(index, split);
        }
        s.groups.focused = split;
        s.set_group_active(split, Some(active));
        split
    }

    #[test]
    fn default_insertion_appends_new_tabs_in_primary_and_split_groups() {
        let unpinned = [
            ("A.ets", false),
            ("B.ets", false),
            ("C.ets", false),
            ("D.ets", false),
        ];
        let mut primary = insertion_state(&unpinned, &[0, 1, 2], 1);
        assert_eq!(
            primary.preferences.editor_options.editor_tabs.insertion,
            TabInsertion::End
        );
        primary.join_group(3, GroupId::PRIMARY);
        assert_eq!(primary.open_tabs, vec![0, 1, 2, 3]);
        assert_eq!(primary.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);

        let mut split = insertion_state(&unpinned, &[0, 1, 2], 0);
        let id = split_with_tabs(&mut split, 1);
        split.join_group(3, id);
        assert_eq!(split.group_tabs(id), vec![0, 1, 2, 3]);
        assert_eq!(split.group_tabs(GroupId::PRIMARY), vec![0, 1, 2]);
    }

    #[test]
    fn next_to_current_inserts_after_active_tab_in_primary_and_split_groups() {
        let unpinned = [
            ("A.ets", false),
            ("B.ets", false),
            ("C.ets", false),
            ("D.ets", false),
        ];
        let mut primary = insertion_state(&unpinned, &[0, 1, 2], 1);
        primary.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        primary.join_group(3, GroupId::PRIMARY);
        assert_eq!(primary.open_tabs, vec![0, 1, 3, 2]);
        assert_eq!(primary.group_tabs(GroupId::PRIMARY), vec![0, 1, 3, 2]);

        let mut split = insertion_state(&unpinned, &[0, 1, 2], 0);
        let id = split_with_tabs(&mut split, 1);
        split.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        split.join_group(3, id);
        assert_eq!(split.open_tabs, vec![0, 1, 3, 2]);
        assert_eq!(split.group_tabs(id), vec![0, 1, 3, 2]);
        assert_eq!(split.group_tabs(GroupId::PRIMARY), vec![0, 1, 2]);
        assert!(split.groups.primary_excluded.contains(&3));
    }

    #[test]
    fn alphabetical_sort_decides_display_order_over_insertion_policy() {
        let unpinned = [
            ("A.ets", false),
            ("B.ets", false),
            ("C.ets", false),
            ("D.ets", false),
        ];
        let mut appended = insertion_state(&unpinned, &[0, 1, 2], 1);
        appended.preferences.editor_options.editor_tabs.alphabetical = true;
        appended.join_group(3, GroupId::PRIMARY);
        let mut next = insertion_state(&unpinned, &[0, 1, 2], 1);
        next.preferences.editor_options.editor_tabs.alphabetical = true;
        next.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        next.join_group(3, GroupId::PRIMARY);
        assert_eq!(appended.open_tabs, vec![0, 1, 2, 3]);
        assert_eq!(next.open_tabs, vec![0, 1, 3, 2]);
        assert_eq!(appended.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);
        assert_eq!(next.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);

        let pinned = [
            ("Z.ets", true),
            ("A.ets", false),
            ("B.ets", false),
            ("C.ets", false),
            ("D.ets", false),
        ];
        let mut sorted = insertion_state(&pinned, &[0, 1, 2, 3], 2);
        sorted.preferences.editor_options.editor_tabs.alphabetical = true;
        sorted.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        sorted.join_group(4, GroupId::PRIMARY);
        assert_eq!(sorted.open_tabs, vec![0, 1, 2, 4, 3]);
        assert_eq!(sorted.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn next_to_current_keeps_pinned_tabs_before_new_unpinned_tabs() {
        let names = [
            ("P.ets", true),
            ("Q.ets", true),
            ("A.ets", false),
            ("B.ets", false),
            ("D.ets", false),
        ];
        let mut pinned_active = insertion_state(&names, &[0, 1, 2, 3], 0);
        {
            let tabs = &mut pinned_active.preferences.editor_options.editor_tabs;
            tabs.insertion = TabInsertion::NextToCurrent;
            tabs.pinned_separate_row = true;
        }
        assert!(
            pinned_active
                .preferences
                .editor_options
                .editor_tabs
                .pinned_row_enabled()
        );
        pinned_active.join_group(4, GroupId::PRIMARY);
        assert_eq!(pinned_active.open_tabs, vec![0, 1, 4, 2, 3]);
        assert_eq!(
            pinned_active.group_tabs(GroupId::PRIMARY),
            vec![0, 1, 4, 2, 3]
        );

        let mut regular_active = insertion_state(&names, &[0, 1, 2, 3], 3);
        regular_active
            .preferences
            .editor_options
            .editor_tabs
            .insertion = TabInsertion::NextToCurrent;
        regular_active.join_group(4, GroupId::PRIMARY);
        assert_eq!(regular_active.open_tabs, vec![0, 1, 2, 3, 4]);
        assert_eq!(
            regular_active.group_tabs(GroupId::PRIMARY),
            vec![0, 1, 2, 3, 4]
        );
    }

    #[test]
    fn batch_new_files_insert_sequentially_while_explicit_order_is_preserved() {
        let names = [
            ("A.ets", false),
            ("B.ets", false),
            ("C.ets", false),
            ("D.ets", false),
            ("E.ets", false),
        ];
        let mut batch = insertion_state(&names, &[0, 1, 2], 1);
        batch.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        batch.join_group(3, GroupId::PRIMARY);
        batch.active_file_index = Some(3);
        if let Some(group) = batch.groups.group_mut(GroupId::PRIMARY) {
            group.active = Some(3);
        }
        batch.join_group(4, GroupId::PRIMARY);
        assert_eq!(batch.open_tabs, vec![0, 1, 3, 4, 2]);

        let mut restored = insertion_state(&names, &[0, 1, 2], 1);
        restored.preferences.editor_options.editor_tabs.insertion = TabInsertion::NextToCurrent;
        restored.join_group_appended(3, GroupId::PRIMARY);
        assert_eq!(restored.open_tabs, vec![0, 1, 2, 3]);
    }

    #[test]
    fn maximize_toggle_collapses_render_tree_and_restores_previous_ratios() {
        let mut s = seeded();
        assert!(!s.groups.can_toggle_maximized());
        assert!(!s.groups.toggle_maximized());
        assert!(!s.groups.is_maximized());
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(1, right);
        s.groups.set_weights(&[], &[3.0, 1.0]);
        s.groups.focused = right;
        assert!(s.groups.can_toggle_maximized());

        assert!(s.groups.toggle_maximized());
        assert_eq!(s.groups.maximized, Some(right));
        assert!(s.groups.is_maximized());
        assert_eq!(s.groups.layout_shape(), LayoutNode::Leaf(right));
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.group_tabs(right), vec![1]);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);

        // Switching files within the maximized group keeps it maximized.
        s.set_group_active(right, Some(1));
        s.change_group(right);
        assert_eq!(s.groups.maximized, Some(right));

        assert!(s.groups.toggle_maximized());
        assert_eq!(s.groups.maximized, None);
        assert!(!s.groups.is_maximized());
        assert!(matches!(
            s.groups.layout_shape(),
            LayoutNode::Branch {
                axis: SplitAxis::Horizontal,
                ..
            }
        ));
        assert!((s.groups.weight(&[], 0).unwrap() - 0.75).abs() < 1e-6);
        assert!((s.groups.weight(&[], 1).unwrap() - 0.25).abs() < 1e-6);
        assert_eq!(s.group_tabs(right), vec![1]);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);

        // Focusing another group restores the split layout.
        s.groups.focused = right;
        assert!(s.groups.toggle_maximized());
        s.change_group(GroupId::PRIMARY);
        assert_eq!(s.groups.maximized, None);
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
    }

    #[test]
    fn maximize_handles_nested_three_panes_and_restores_after_closing_maximized_group() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        s.join_group(1, right);
        s.join_group(2, down);
        s.groups.set_weights(&[], &[2.0, 3.0]);
        s.groups.set_weights(&[1], &[7.0, 3.0]);
        s.groups.focused = down;
        if let Some(group) = s.groups.group_mut(down) {
            group.active = Some(2);
        }

        assert!(s.groups.toggle_maximized());
        assert_eq!(s.groups.maximized, Some(down));
        assert_eq!(s.groups.layout_shape(), LayoutNode::Leaf(down));
        assert_eq!(s.groups.leaf_count(), 3);
        assert_eq!(s.group_tabs(right), vec![1]);
        assert_eq!(s.group_tabs(down), vec![2]);
        assert_eq!(s.group_tabs(GroupId::PRIMARY), vec![0, 1, 2, 3]);
        assert!((s.groups.weight(&[], 1).unwrap() - 0.6).abs() < 1e-6);
        assert!((s.groups.weight(&[1], 0).unwrap() - 0.7).abs() < 1e-6);

        assert!(s.groups.toggle_maximized());
        assert_eq!(s.groups.maximized, None);
        let LayoutNode::Branch {
            axis: SplitAxis::Horizontal,
            children,
        } = s.groups.layout_shape()
        else {
            panic!("restored layout must keep the horizontal root");
        };
        assert_eq!(children.len(), 2);
        assert!(matches!(children[0], LayoutNode::Leaf(GroupId::PRIMARY)));
        let LayoutNode::Branch {
            axis: SplitAxis::Vertical,
            children: nested,
        } = &children[1]
        else {
            panic!("restored nested branch must stay vertical");
        };
        assert!(matches!(nested[0], LayoutNode::Leaf(id) if id == right));
        assert!(matches!(nested[1], LayoutNode::Leaf(id) if id == down));
        assert!((s.groups.weight(&[], 1).unwrap() - 0.6).abs() < 1e-6);
        assert!((s.groups.weight(&[1], 0).unwrap() - 0.7).abs() < 1e-6);

        // Closing the maximized group restores a sane two-pane layout.
        s.groups.focused = down;
        assert!(s.groups.toggle_maximized());
        assert!(s.close_group_transfer(down));
        assert_eq!(s.groups.maximized, None);
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.focused, right);
        assert!(s.groups.contains(right, 2));
        assert!(matches!(
            s.groups.layout_shape(),
            LayoutNode::Branch {
                axis: SplitAxis::Horizontal,
                ..
            }
        ));
        // Closing the remaining split leaves one group with maximize disabled.
        assert!(s.close_group_transfer(right));
        assert_eq!(s.groups.leaf_count(), 1);
        assert!(!s.groups.can_toggle_maximized());
        assert!(!s.groups.toggle_maximized());
    }

    fn three_columns() -> (IdeState, GroupId, GroupId) {
        let mut s = seeded();
        s.files[1].dirty = true;
        s.files[2].pinned = true;
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let third = s.groups.split_group(right, SplitDirection::Right).unwrap();
        s.join_group(1, right);
        s.join_group(2, third);
        s.groups.primary_excluded.insert(1);
        s.groups.primary_excluded.insert(2);
        s.set_group_active(GroupId::PRIMARY, Some(0));
        s.set_group_active(right, Some(1));
        s.set_group_active(third, Some(2));
        s.groups.group_mut(GroupId::PRIMARY).unwrap().cursor = (1, 1);
        s.groups.group_mut(right).unwrap().cursor = (2, 2);
        s.groups.group_mut(third).unwrap().cursor = (3, 3);
        (s, right, third)
    }

    #[test]
    fn unsplit_merges_one_adjacent_group_and_unsplit_all_restores_single() {
        // Focusing the primary group only drops its nearest neighbor and keeps
        // the primary document, cursor, dirty tab and pinned tab.
        let (mut s, _right, third) = three_columns();
        s.groups.focused = GroupId::PRIMARY;
        s.active_file_index = Some(0);
        s.cursor_line = 4;
        s.cursor_column = 5;
        assert!(s.close_adjacent_split());
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.group_ids(), vec![GroupId::PRIMARY, third]);
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
        assert_eq!(s.active_file_index, Some(0));
        assert_eq!((s.cursor_line, s.cursor_column), (4, 5));
        assert!(s.files[1].dirty);
        assert!(s.files[2].pinned);
        assert!(s.open_tabs.contains(&1) && s.open_tabs.contains(&2));
        assert!(s.groups.contains(GroupId::PRIMARY, 1));
        assert!(s.groups.contains(third, 2));

        // Focusing a secondary group merges only that group into its adjacent
        // neighbor; the scope never expands to every split group.
        let (mut s, right, _third) = three_columns();
        s.groups.focused = right;
        s.active_file_index = Some(1);
        s.cursor_line = 6;
        s.cursor_column = 7;
        assert!(s.close_adjacent_split());
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
        assert_eq!(s.active_file_index, Some(0));
        assert_eq!((s.cursor_line, s.cursor_column), (1, 1));
        assert!(s.files[1].dirty);
        assert!(s.files[2].pinned);
        assert!(s.groups.contains(GroupId::PRIMARY, 1));

        let (mut s, right, third) = three_columns();
        s.groups.focused = third;
        s.active_file_index = Some(2);
        s.cursor_line = 8;
        s.cursor_column = 9;
        assert!(s.close_adjacent_split());
        assert_eq!(s.groups.leaf_count(), 2);
        assert_eq!(s.groups.focused, right);
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!((s.cursor_line, s.cursor_column), (2, 2));
        assert!(s.groups.contains(right, 2));
        assert!(s.files[1].dirty);
        assert!(s.files[2].pinned);

        // Unsplit All merges every remaining group and preserves the focused
        // document, cursor, open tabs, dirty state and pinned state.
        let (mut s, right, _third) = three_columns();
        s.groups.focused = right;
        s.active_file_index = Some(1);
        s.cursor_line = 10;
        s.cursor_column = 11;
        s.editor_cursor_line = 11;
        s.editor_cursor_col = 12;
        assert!(s.unsplit_all());
        assert_eq!(s.groups.leaf_count(), 1);
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!((s.cursor_line, s.cursor_column), (10, 11));
        assert_eq!((s.editor_cursor_line, s.editor_cursor_col), (11, 12));
        assert_eq!(s.open_tabs, vec![0, 1, 2, 3]);
        for index in 0..4 {
            assert!(s.groups.contains(GroupId::PRIMARY, index));
        }
        assert!(s.files[1].dirty);
        assert!(s.files[2].pinned);

        let mut single = seeded();
        assert!(!single.close_adjacent_split());
        assert!(!single.unsplit_all());
        assert_eq!(single.groups.leaf_count(), 1);
    }

    #[test]
    fn unsplit_keeps_the_active_document_and_primary_state() {
        let mut s = seeded();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.join_group(1, split);
        s.sync_focused_group();
        s.groups.focused = split;
        s.active_file_index = Some(1);
        s.cursor_line = 2;
        s.cursor_column = 5;
        s.editor_cursor_line = 3;
        s.editor_cursor_col = 6;
        s.split_mode = Some(SplitDirection::Right);
        s.unsplit();
        assert_eq!(s.active_file_index, Some(1));
        assert_eq!(s.groups.focused, GroupId::PRIMARY);
        assert_eq!(s.groups.leaf_count(), 1);
        assert_eq!(s.split_mode, None);
        assert_eq!(s.split_file_index, None);
        let group = s.groups.group(GroupId::PRIMARY).unwrap();
        assert_eq!(group.active, Some(1));
        assert_eq!(group.cursor, (2, 5));
        assert!(s.groups.contains(GroupId::PRIMARY, 1));
    }

    #[test]
    fn splitter_order_wraps_and_keeps_tabs_content_and_cursors_across_groups() {
        let mut s = seeded();
        assert_eq!(s.groups.adjacent_group(GroupId::PRIMARY, true), None);
        assert_eq!(s.groups.adjacent_group(GroupId::PRIMARY, false), None);
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        s.groups.set_weights(&[], &[3.0, 1.0]);
        s.groups.set_weights(&[1], &[4.0, 1.0]);
        let ids = vec![GroupId::PRIMARY, right, down];
        assert_eq!(s.groups.group_ids(), ids);
        assert_eq!(s.groups.adjacent_group(GroupId::PRIMARY, true), Some(right));
        assert_eq!(s.groups.adjacent_group(right, true), Some(down));
        assert_eq!(s.groups.adjacent_group(down, true), Some(GroupId::PRIMARY));
        assert_eq!(s.groups.adjacent_group(GroupId::PRIMARY, false), Some(down));
        assert_eq!(s.groups.adjacent_group(down, false), Some(right));
        assert_eq!(
            s.groups.adjacent_group(right, false),
            Some(GroupId::PRIMARY)
        );

        s.join_group_appended(1, right);
        s.groups.primary_excluded.insert(1);
        s.join_group_appended(3, down);
        s.groups.primary_excluded.insert(3);
        s.groups.focused = GroupId::PRIMARY;
        s.active_file_index = Some(0);
        s.cursor_line = 0;
        s.cursor_column = 1;
        s.editor_cursor_line = 1;
        s.editor_cursor_col = 2;
        s.groups.group_mut(GroupId::PRIMARY).unwrap().active = Some(0);
        s.groups.group_mut(GroupId::PRIMARY).unwrap().cursor = (0, 1);
        s.groups.group_mut(right).unwrap().active = Some(1);
        s.groups.group_mut(right).unwrap().cursor = (1, 3);
        s.groups.group_mut(down).unwrap().active = Some(3);
        s.groups.group_mut(down).unwrap().cursor = (2, 4);
        let tabs_before: Vec<_> = ids.iter().map(|&id| s.group_tabs(id)).collect();
        let open_before = s.open_tabs.clone();
        let contents_before: Vec<_> = s.files.iter().map(|file| file.content.clone()).collect();
        let mut visited = Vec::new();
        for (forward, target, active, cursor) in [
            (true, right, 1, (1, 3)),
            (true, down, 3, (2, 4)),
            (true, GroupId::PRIMARY, 0, (0, 1)),
            (false, down, 3, (2, 4)),
            (false, right, 1, (1, 3)),
            (false, GroupId::PRIMARY, 0, (0, 1)),
        ] {
            let next = s.groups.adjacent_group(s.groups.focused, forward).unwrap();
            assert_eq!(next, target);
            s.change_group(next);
            assert_eq!(s.groups.focused, target);
            assert_eq!(s.active_file_index, Some(active));
            assert_eq!((s.cursor_line, s.cursor_column), cursor);
            assert_eq!(s.groups.group_ids(), ids);
            visited.push(target);
        }
        assert_eq!(
            visited,
            vec![right, down, GroupId::PRIMARY, down, right, GroupId::PRIMARY]
        );
        assert_eq!(s.groups.group_mut(GroupId::PRIMARY).unwrap().cursor, (0, 1));
        assert_eq!(s.groups.group_mut(right).unwrap().cursor, (1, 3));
        assert_eq!(s.groups.group_mut(down).unwrap().cursor, (2, 4));
        assert_eq!(
            s.groups.group_mut(GroupId::PRIMARY).unwrap().active,
            Some(0)
        );
        assert_eq!(s.groups.group_mut(right).unwrap().active, Some(1));
        assert_eq!(s.groups.group_mut(down).unwrap().active, Some(3));
        assert_eq!(
            ids.iter().map(|&id| s.group_tabs(id)).collect::<Vec<_>>(),
            tabs_before
        );
        assert_eq!(s.open_tabs, open_before);
        assert_eq!(
            s.files
                .iter()
                .map(|file| file.content.clone())
                .collect::<Vec<_>>(),
            contents_before
        );
    }

    fn stretch_state(s: &IdeState) -> StretchState {
        s.groups.stretch_state()
    }

    #[test]
    fn single_pane_disables_every_stretch_direction() {
        let mut s = seeded();
        let state = stretch_state(&s);
        for direction in StretchDirection::ALL {
            assert_eq!(state.get(direction), StretchAvailability::Unavailable);
        }
        assert!(!s.stretch_focused(StretchDirection::Left));
    }

    #[test]
    fn horizontal_split_enables_left_right_stretch_and_moves_the_splitter() {
        let mut s = seeded();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.groups.focused = split;
        s.groups.set_extent(&[], 800.);
        let state = stretch_state(&s);
        assert_eq!(state.left, StretchAvailability::Enabled);
        assert_eq!(state.right, StretchAvailability::Enabled);
        assert_eq!(state.top, StretchAvailability::Unavailable);
        assert_eq!(state.bottom, StretchAvailability::Unavailable);

        let content = 800. - 1.;
        let before = s.groups.weight(&[], 0).unwrap();
        assert!(s.stretch_focused(StretchDirection::Left));
        let after_left = s.groups.weight(&[], 0).unwrap();
        assert!((after_left - (before - 48. / content)).abs() < 1e-4);
        assert!((s.split_ratio.unwrap() - after_left).abs() < 1e-6);
        assert!(s.stretch_focused(StretchDirection::Right));
        assert!((s.groups.weight(&[], 0).unwrap() - before).abs() < 1e-4);

        // With the primary group focused, Right still moves the splitter to
        // the right, growing the focused (left) group.
        s.groups.focused = GroupId::PRIMARY;
        let before = s.groups.weight(&[], 0).unwrap();
        assert!(s.stretch_focused(StretchDirection::Right));
        assert!(s.groups.weight(&[], 0).unwrap() > before);
    }

    #[test]
    fn vertical_split_enables_top_bottom_stretch_and_moves_the_splitter() {
        let mut s = seeded();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Down)
            .unwrap();
        s.groups.focused = split;
        s.groups.set_extent(&[], 800.);
        let state = stretch_state(&s);
        assert_eq!(state.left, StretchAvailability::Unavailable);
        assert_eq!(state.right, StretchAvailability::Unavailable);
        assert_eq!(state.top, StretchAvailability::Enabled);
        assert_eq!(state.bottom, StretchAvailability::Enabled);

        let before = s.groups.weight(&[], 0).unwrap();
        assert!(s.stretch_focused(StretchDirection::Top));
        let after_top = s.groups.weight(&[], 0).unwrap();
        assert!(after_top < before);
        assert!(s.stretch_focused(StretchDirection::Bottom));
        assert!((s.groups.weight(&[], 0).unwrap() - before).abs() < 1e-4);
    }

    #[test]
    fn nested_groups_stretch_the_nearest_adjacent_splitter() {
        let mut s = seeded();
        let right = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        let down = s.groups.split_group(right, SplitDirection::Down).unwrap();
        s.groups.focused = down;
        s.groups.set_extent(&[], 800.);
        s.groups.set_extent(&[1], 600.);
        let state = stretch_state(&s);
        for direction in StretchDirection::ALL {
            assert_eq!(state.get(direction), StretchAvailability::Enabled);
        }

        assert!(s.stretch_focused(StretchDirection::Left));
        assert!(s.groups.weight(&[], 0).unwrap() < 0.5);
        assert!((s.groups.weight(&[1], 0).unwrap() - 0.5).abs() < 1e-6);
        assert!(s.stretch_focused(StretchDirection::Right));
        assert!((s.groups.weight(&[], 0).unwrap() - 0.5).abs() < 1e-4);

        assert!(s.stretch_focused(StretchDirection::Top));
        assert!(s.groups.weight(&[1], 0).unwrap() < 0.5);
        assert!((s.groups.weight(&[], 0).unwrap() - 0.5).abs() < 1e-4);
        assert!(s.stretch_focused(StretchDirection::Bottom));
        assert!((s.groups.weight(&[1], 0).unwrap() - 0.5).abs() < 1e-4);
    }

    #[test]
    fn stretch_clamps_at_minimum_and_stops_compressing_the_neighbor() {
        let mut s = seeded();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.groups.focused = split;
        s.groups.set_extent(&[], 800.);
        let content = 800. - 1.;
        let min_weight = EDITOR_PANE_MIN / content;

        let mut steps = 0;
        while s.stretch_focused(StretchDirection::Left) {
            steps += 1;
            assert!(steps < 20);
            assert!(s.groups.weight(&[], 0).unwrap() >= min_weight - 1e-4);
        }
        assert!(steps > 0);
        let clamped = s.groups.weight(&[], 0).unwrap();
        assert!((clamped - min_weight).abs() < 1e-4);
        assert_eq!(
            s.groups.stretch_availability(StretchDirection::Left),
            StretchAvailability::InsufficientSpace
        );
        assert!(!s.stretch_focused(StretchDirection::Left));
        assert!((s.groups.weight(&[], 0).unwrap() - clamped).abs() < 1e-6);
        assert_eq!(
            s.groups.stretch_availability(StretchDirection::Right),
            StretchAvailability::Enabled
        );
        assert!(s.stretch_focused(StretchDirection::Right));
        assert!(s.groups.weight(&[], 0).unwrap() > clamped);
    }

    #[test]
    fn stretch_availability_refreshes_after_orientation_change_and_close() {
        let mut s = seeded();
        let split = s
            .groups
            .split_group(GroupId::PRIMARY, SplitDirection::Right)
            .unwrap();
        s.groups.focused = split;
        s.groups.set_extent(&[], 800.);
        assert_eq!(stretch_state(&s).left, StretchAvailability::Enabled);
        if let SplitNode::Branch { axis, .. } = &mut s.groups.tree {
            *axis = SplitAxis::Vertical;
        }
        s.reconcile_split_mode();
        let rotated = stretch_state(&s);
        assert_eq!(rotated.left, StretchAvailability::Unavailable);
        assert_eq!(rotated.right, StretchAvailability::Unavailable);
        assert_eq!(rotated.top, StretchAvailability::Enabled);
        assert_eq!(rotated.bottom, StretchAvailability::Enabled);

        assert!(s.close_group_transfer(split));
        let single = stretch_state(&s);
        for direction in StretchDirection::ALL {
            assert_eq!(single.get(direction), StretchAvailability::Unavailable);
        }
    }
}

//! Orthographic projection of textured UI planes. Picking inverts the same
//! affine transform used by NSH to paint each plane, frontmost first.
use super::*;
use nsh_core::canvas::{CanvasImage, CanvasOp, Num};
use nsh_core::{
    TouchEvent, TouchPhase,
    geometry::{ScaledPixels, point, size},
};

pub(super) const DEFAULT_YAW: f32 = 0.62;
pub(super) const DEFAULT_PITCH: f32 = 0.42;
pub(super) const DEFAULT_GAP: f32 = 0.07;
const MAX_GAP: f32 = 0.5;

pub(super) fn reset(s: &mut InspectorPanelState) {
    s.yaw = DEFAULT_YAW;
    s.pitch = DEFAULT_PITCH;
    s.gap = DEFAULT_GAP;
}

struct Layer {
    index: usize,
    rect: UiRect,
    matrix: [f32; 6],
}

impl Layer {
    fn contains(&self, x: f32, y: f32) -> bool {
        let [a, b, c, d, e, f] = self.matrix;
        let det = a * d - b * c;
        if det.abs() < f32::EPSILON {
            return false;
        }
        let left = ((x - e) * d - (y - f) * c) / det;
        let top = ((y - f) * a - (x - e) * b) / det;
        (self.rect.left as f32..self.rect.right as f32).contains(&left)
            && (self.rect.top as f32..self.rect.bottom as f32).contains(&top)
    }
}

fn project(s: &InspectorPanelState, viewport: (f32, f32)) -> Vec<Layer> {
    let Some(frame) = &s.snapshot else {
        return vec![];
    };
    let (w, h) = snapshot_screen_size(frame);
    let (w, h) = (w as f32, h as f32);
    let mut nodes = s
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.visible && n.rect.is_some_and(|r| !r.is_empty()))
        .collect::<Vec<_>>();
    nodes.sort_by_key(|(_, n)| n.depth);
    let spacing = s.gap * w.max(h);
    let z = nodes.last().map_or(0., |(_, n)| n.depth as f32 * spacing);
    let (sy, cy) = s.yaw.sin_cos();
    let (sp, cp) = s.pitch.sin_cos();
    let fit = ((viewport.0 - 18.) / (cy * w + sy.abs() * z))
        .min((viewport.1 - 18.) / (sp.abs() * (sy.abs() * w + cy * z) + cp * h));
    if fit <= 0. {
        return vec![];
    }
    let (a, b, d) = (cy * fit, sp * sy * fit, cp * fit);
    nodes
        .into_iter()
        .map(|(index, n)| {
            let dz = n.depth as f32 * spacing - z / 2.;
            let x = (viewport.0 - a * w) / 2. + fit * sy * dz;
            let y = (viewport.1 - b * w - d * h) / 2. - fit * sp * cy * dz;
            Layer {
                index,
                rect: n.rect.unwrap(),
                matrix: [a, b, 0., d, x, y],
            }
        })
        .collect()
}

/// A screenshot contains the final composition. Cropping a container would
/// duplicate all descendants that are drawn on their own planes.
fn texture(s: &InspectorPanelState, index: usize) -> Option<(&Arc<str>, bool)> {
    let node = s.nodes.get(index)?;
    if let Some(uri) = s
        .textures
        .get(node.component_id.as_ref().unwrap_or(&node.id))
    {
        return Some((uri, false));
    }
    if s.nodes
        .get(index + 1)
        .is_some_and(|next| next.depth > node.depth)
    {
        return None;
    }
    Some((s.screenshot_uri.as_ref()?, true))
}

fn paint(s: &InspectorPanelState, viewport: (f32, f32)) -> Painter {
    let mut painter = Painter::new();
    for layer in project(s, viewport) {
        let node = &s.nodes[layer.index];
        let selected = s.selected_idx == Some(layer.index) || bound(s, node);
        let r = layer.rect;
        let (x, y, w, h) = (
            r.left as f32,
            r.top as f32,
            r.width() as f32,
            r.height() as f32,
        );
        let dest = Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        };
        painter = painter.save().transform(layer.matrix);
        // The same screenshot may back hundreds of crops. Share its URI
        // instead of allocating a copy for every draw command on each drag.
        if let Some((uri, crop)) = texture(s, layer.index) {
            let source = crop.then_some(Bounds {
                origin: point(ScaledPixels(x), ScaledPixels(y)),
                size: size(ScaledPixels(w), ScaledPixels(h)),
            });
            painter = painter.op(CanvasOp::DrawImage {
                image: CanvasImage { uri: uri.clone() },
                source,
                dest: [x, y, w, h].map(Num::Const),
            });
        } else {
            painter = painter
                .fill_color(color(crate::theme::role("ring")).opacity(0.06))
                .fill_rect(x, y, w, h);
        }
        let line = if selected { 2.5 } else { 0.9 };
        let tint = if selected {
            color(crate::theme::warning())
        } else {
            color(crate::theme::role("ring")).opacity(0.77)
        };
        painter = painter
            .stroke_color(tint)
            .line_width(line / layer.matrix[3])
            .stroke_rect(dest)
            .restore();
    }
    painter
}

pub(super) fn panel() -> impl IntoElement {
    let bounds = signal((0., 0.));
    let start = signal(None::<(f32, f32, f32, f32)>);
    let dragged = signal(false);
    view()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .flex_col()
        .child(
            view()
                .w_full()
                .h(px(28.))
                .flex_row()
                .items_center()
                .px_2()
                .child(
                    text(tr("inspector.spacing"))
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(12.))
                        .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::Minus,
                        tr("inspector.spacing_less"),
                        || false,
                        || inspector_state().update(|s| s.gap = (s.gap - 0.02).max(0.)),
                    )
                    .test_id("inspector.spacing-less")
                    .disabled(|| inspector_state().with(|s| s.gap <= 0.)),
                )
                .child(
                    text(|| {
                        SharedString::from(
                            inspector_state().with(|s| format!("{:.0}%", s.gap * 100.)),
                        )
                    })
                    .text_size(px(11.))
                    .text_color(|| theme().foreground),
                )
                .child(
                    icon_button(
                        Lucide::Plus,
                        tr("inspector.spacing_more"),
                        || false,
                        || inspector_state().update(|s| s.gap = (s.gap + 0.02).min(MAX_GAP)),
                    )
                    .test_id("inspector.spacing-more")
                    .disabled(|| inspector_state().with(|s| s.gap >= MAX_GAP)),
                )
                .child(
                    icon_button(
                        Lucide::RotateCcw,
                        tr("inspector.reset_view"),
                        || false,
                        || inspector_state().update(reset),
                    )
                    .test_id("inspector.reset-view"),
                )
                .child(
                    text(tr("inspector.rotate"))
                        .flex_1()
                        .min_w(px(0.))
                        .truncate()
                        .text_size(px(11.))
                        .text_color(|| theme().muted_foreground),
                ),
        )
        .child(
            view()
                .relative()
                .w_full()
                .flex_1()
                .min_h(px(0.))
                .overflow_hidden()
                .on_layout(move |b: &Bounds<Points>| bounds.set((b.size.width.0, b.size.height.0)))
                .child(
                    canvas(move || inspector_state().with(|s| paint(s, bounds.get())))
                        .absolute()
                        .inset_0(),
                )
                .child(
                    view()
                        .test_id("inspector-depth")
                        .absolute()
                        .inset_0()
                        .on_touch(move |event: &TouchEvent| {
                            let Some(p) = event.points.iter().find(|p| p.changed) else {
                                return;
                            };
                            let (x, y) = (p.location.x.0, p.location.y.0);
                            match event.phase {
                                TouchPhase::Start => {
                                    dragged.set(false);
                                    start.set(Some(
                                        inspector_state()
                                            .with_untracked(|s| (x, y, s.yaw, s.pitch)),
                                    ));
                                }
                                TouchPhase::Move => {
                                    if let Some((left, top, yaw, pitch)) = start.get_untracked()
                                        && (x - left).abs() + (y - top).abs() > 3.
                                    {
                                        dragged.set(true);
                                        inspector_state().update(|s| {
                                            s.yaw = (yaw + (x - left) * 0.01).clamp(-1.42, 1.42);
                                            s.pitch = (pitch - (y - top) * 0.01).clamp(-1.42, 1.42);
                                        });
                                    }
                                }
                                TouchPhase::End => {
                                    if start.get_untracked().is_some()
                                        && !dragged.get_untracked()
                                        && let Some(layer) = inspector_state()
                                            .with_untracked(|s| project(s, bounds.get_untracked()))
                                            .into_iter()
                                            .rev()
                                            .find(|l| l.contains(x, y))
                                    {
                                        set_inspector_selected_idx(layer.index);
                                    }
                                    start.set(None);
                                }
                                TouchPhase::Cancel => start.set(None),
                            }
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_do_not_repeat_children_from_the_composited_screenshot() {
        let mut s = InspectorPanelState {
            screenshot_uri: Some(Arc::from("composite")),
            nodes: vec![
                UiInspectorNode {
                    id: "parent".into(),
                    ..Default::default()
                },
                UiInspectorNode {
                    id: "child".into(),
                    depth: 1,
                    ..Default::default()
                },
                UiInspectorNode {
                    id: "sibling".into(),
                    depth: 1,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert!(texture(&s, 0).is_none());
        let (a, crop) = texture(&s, 1).unwrap();
        let (b, _) = texture(&s, 2).unwrap();
        assert!(crop && Arc::ptr_eq(a, b));
        s.textures
            .insert("parent".into(), Arc::from("parent image"));
        let (uri, crop) = texture(&s, 0).unwrap();
        assert_eq!(&**uri, "parent image");
        assert!(!crop);
    }

    #[test]
    fn picking_tracks_rotated_layer_depth_and_spacing() {
        let node = UiInspectorNode {
            visible: true,
            rect: UiRect::parse("[0,0][100,100]"),
            ..Default::default()
        };
        let mut s = InspectorPanelState {
            snapshot: Some(Arc::new(UiInspectorSnapshot {
                screen_width: 100,
                screen_height: 100,
                ..Default::default()
            })),
            nodes: vec![node.clone(), UiInspectorNode { depth: 2, ..node }],
            ..Default::default()
        };
        for yaw in [-1., 0., 1.] {
            s.yaw = yaw;
            let layers = project(&s, (300., 300.));
            assert_eq!(
                layers
                    .iter()
                    .rev()
                    .find(|l| l.contains(150., 150.))
                    .unwrap()
                    .index,
                1
            );
            assert!(!layers[1].contains(0., 0.));
            assert_ne!(layers[0].matrix, layers[1].matrix);
        }
        s.gap = 0.;
        let flat = project(&s, (300., 300.));
        assert_eq!(flat[0].matrix, flat[1].matrix);
    }
}

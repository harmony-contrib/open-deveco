use super::{check_cancel, ensure_owner, ux::valid};
use open_deveco_core::{
    CoreError, CoreResult, DeviceService, GraphicsFrameCapture, GraphicsStep, OverdrawRegion,
    UiRect,
};
use regex::Regex;

fn field<'a>(line: &'a str, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        line.split_once(key)
            .map(|(_, v)| v.trim_start_matches([' ', ':', '=']))
    })
}

fn number<'a>(line: &'a str, keys: &[&str]) -> Option<&'a str> {
    field(line, keys)?
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
}

fn render_steps(raw: &str, bundle: &str, pid: Option<u32>) -> Vec<GraphicsStep> {
    let target = Regex::new(&format!(
        r"(?:^|[^\w.-]){}(?:$|[^\w.-])",
        regex::escape(bundle)
    ))
    .unwrap();
    let mut steps = Vec::new();
    let mut owner = None;
    for line in raw.lines() {
        let content = line.trim_start_matches([' ', '\t', '|', '+', '-', '>']);
        if content.is_empty() {
            continue;
        }
        let depth = line.len() - content.len();
        // RenderService node IDs use the owning PID in the high word.
        // innerAbsDrawRect is absolute x/y/width/height, unlike uitest bounds.
        if let Some((kind, fields)) = content.split_once("_NODE[") {
            let Some(id) = fields.split(']').next().and_then(|v| v.parse::<u64>().ok()) else {
                continue;
            };
            if pid != Some((id >> 32) as u32)
                || content.contains("IsPureContainer: true")
                || content.contains("Visible: 0")
            {
                continue;
            }
            let Some(mut rect) = field(content, &["innerAbsDrawRect:"]).and_then(UiRect::parse)
            else {
                continue;
            };
            rect.right = rect.left.saturating_add(rect.right);
            rect.bottom = rect.top.saturating_add(rect.bottom);
            if !valid(rect) {
                continue;
            }
            let base = *owner.get_or_insert(depth);
            steps.push(GraphicsStep {
                name: format!("{kind} #{}", id as u32),
                depth: depth.saturating_sub(base) / 2,
                rect,
                duration_ms: number(content, &["durationMs", "costMs", "elapsedMs"])
                    .and_then(|s| s.parse::<f64>().ok())
                    .filter(|v| v.is_finite()),
                texture_bytes: number(content, &["textureBytes"]).and_then(|v| v.parse().ok()),
                framebuffer_bytes: number(content, &["framebufferBytes"])
                    .and_then(|v| v.parse().ok()),
            });
            continue;
        }
        if owner.is_some_and(|base| depth <= base) || content.contains("SurfaceNode") {
            owner = None;
        }
        if target.is_match(content) {
            owner = Some(depth)
        }
        let Some(base) = owner else { continue };
        let Some(rect) = field(
            content,
            &["dstRect", "absRect", "drawRect", "bounds", "rect="],
        )
        .and_then(UiRect::parse)
        .filter(|r| valid(*r)) else {
            continue;
        };
        let name = content
            .split([' ', '(', '[', ':'])
            .next()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect();
        let duration_ms = number(content, &["durationMs", "costMs", "elapsedMs"])
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite());
        steps.push(GraphicsStep {
            name,
            depth: depth - base,
            rect,
            duration_ms,
            texture_bytes: number(content, &["textureBytes"]).and_then(|v| v.parse().ok()),
            framebuffer_bytes: number(content, &["framebufferBytes"]).and_then(|v| v.parse().ok()),
        });
    }
    steps
}

pub(crate) fn capture(
    device: &dyn DeviceService,
    id: &str,
    bundle: &str,
    cancel: &std::sync::atomic::AtomicBool,
) -> CoreResult<GraphicsFrameCapture> {
    // A device call can block. Don't start the next one after Cancel.
    check_cancel(cancel)?;
    ensure_owner(device, id, bundle)?;
    check_cancel(cancel)?;
    let pid = device.resolve_pid(id, bundle)?;
    check_cancel(cancel)?;
    let tree = device.render_tree(id);
    check_cancel(cancel)?;
    let mut steps = tree
        .map(|s| render_steps(&s, bundle, pid))
        .unwrap_or_default();
    check_cancel(cancel)?;
    let snapshot = super::scoped_page(device.capture_ui_inspector(id)?, bundle)?;
    check_cancel(cancel)?;
    ensure_owner(device, id, bundle)?;
    check_cancel(cancel)?;
    let layout_only = steps.is_empty();
    if layout_only {
        steps = snapshot
            .nodes
            .iter()
            .filter(|n| n.visible)
            .filter_map(|n| {
                Some(GraphicsStep {
                    name: n.widget_type.clone(),
                    depth: n.depth,
                    rect: n.rect.filter(|r| valid(*r))?,
                    duration_ms: None,
                    texture_bytes: None,
                    framebuffer_bytes: None,
                })
            })
            .collect();
    }
    if steps.is_empty() || snapshot.screen_width == 0 || snapshot.screen_height == 0 {
        return Err(CoreError::ProcessFailed("Empty render tree".into()));
    }
    Ok(GraphicsFrameCapture {
        steps,
        snapshot,
        layout_only,
    })
}

/// Rasterize the selected drawing prefix with a difference grid. Adjacent cells
/// of the same level share an overlay, keeping the view independent of pixels.
pub(crate) fn overdraw(frame: &GraphicsFrameCapture, count: usize) -> Vec<OverdrawRegion> {
    let width = i64::from(frame.snapshot.screen_width);
    let height = i64::from(frame.snapshot.screen_height);
    if width == 0 || height == 0 || width > 65535 || height > 65535 {
        return vec![];
    }
    let cell = ((width.max(height) + 95) / 96).max(1);
    let w = ((width + cell - 1) / cell) as usize;
    let h = ((height + cell - 1) / cell) as usize;
    let mut grid = vec![vec![0i32; w + 1]; h + 1];
    for step in frame.steps.iter().take(count) {
        let r = step.rect;
        let (x0, x1) = (i64::from(r.left).max(0), i64::from(r.right).min(width));
        let (y0, y1) = (i64::from(r.top).max(0), i64::from(r.bottom).min(height));
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (x0, x1) = ((x0 / cell) as usize, ((x1 + cell - 1) / cell) as usize);
        let (y0, y1) = ((y0 / cell) as usize, ((y1 + cell - 1) / cell) as usize);
        grid[y0][x0] += 1;
        grid[y1][x1] += 1;
        grid[y0][x1] -= 1;
        grid[y1][x0] -= 1;
    }
    let mut result = Vec::<OverdrawRegion>::new();
    for y in 0..h {
        let mut row = 0;
        let mut start = 0;
        let mut level = 0;
        for x in 0..=w {
            row += grid[y][x];
            grid[y][x] = row + if y == 0 { 0 } else { grid[y - 1][x] };
            let current = grid[y][x].clamp(0, 4) as u8;
            if current == level {
                continue;
            }
            if level != 0 {
                let rect = UiRect {
                    left: (start as i64 * cell) as i32,
                    top: (y as i64 * cell) as i32,
                    right: (x as i64 * cell).min(width) as i32,
                    bottom: ((y + 1) as i64 * cell).min(height) as i32,
                };
                if let Some(region) = result.iter_mut().rev().take(w).find(|r| {
                    r.layers == level
                        && r.rect.left == rect.left
                        && r.rect.right == rect.right
                        && r.rect.bottom == rect.top
                }) {
                    region.rect.bottom = rect.bottom;
                } else {
                    result.push(OverdrawRegion {
                        rect,
                        layers: level,
                    });
                }
            }
            start = x;
            level = current;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn target_only_prefix_and_four_color_scale() {
        let steps = render_steps(
            "SurfaceNode [org.demo] bounds=[0,0][20,10]\n  CanvasNode dstRect=[0,0][15,10] costMs=2.5\n  DrawRect bounds=[0,0][10,10] textureBytes=80\n  DrawRect bounds=[0,0][5,10]\nSurfaceNode [org.demo.other] bounds=[0,0][20,10]",
            "org.demo",
            None,
        );
        let native = render_steps(
            "  | CANVAS_NODE[30064771073], innerAbsDrawRect: [200, 300, 40, 50]\n  | CANVAS_NODE[8589934593], innerAbsDrawRect: [0, 0, 100, 100]",
            "org.demo",
            Some(7),
        );
        assert_eq!(native.len(), 1);
        assert_eq!(native[0].rect.bottom, 350);
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[1].duration_ms, Some(2.5));
        assert_eq!(steps[2].texture_bytes, Some(80));
        let mut frame = GraphicsFrameCapture {
            steps,
            ..Default::default()
        };
        frame.snapshot.screen_width = 20;
        frame.snapshot.screen_height = 10;
        assert_eq!(overdraw(&frame, 2).len(), 2);
        let levels = overdraw(&frame, 4);
        assert_eq!(
            levels.iter().map(|r| r.layers).collect::<Vec<_>>(),
            [4, 3, 2, 1]
        );
        assert_eq!(levels[0].rect.bottom, 10);
    }
}

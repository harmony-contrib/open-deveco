//! Shared RenderService frame parsing for AppAnalyzer overdraw and the
//! standalone Graphics Profiler. Device data is parsed here, never in the UI.
use open_deveco_core::{
    CoreError, CoreResult, DeviceService, GraphicsCounter, GraphicsCounterKind, GraphicsDrawCall,
    GraphicsFrameCapture, GraphicsPassKind, GraphicsProfilerPreferences, GraphicsRenderPass,
    GraphicsResource, GraphicsResourceKind, GraphicsStep, OverdrawRegion, ProfileSampleKind,
    ProfileTarget, UiRect,
};
use regex::Regex;
use std::sync::atomic::{AtomicBool, Ordering};

fn cancelled() -> CoreError {
    CoreError::ProcessFailed("Graphics capture cancelled".into())
}

fn check_cancel(cancel: &AtomicBool) -> CoreResult<()> {
    if cancel.load(Ordering::Acquire) {
        return Err(cancelled());
    }
    Ok(())
}

fn ensure_owner(device: &dyn DeviceService, id: &str, bundle: &str) -> CoreResult<()> {
    if bundle.is_empty() || id.is_empty() || device.foreground_bundle(id)? != bundle {
        return Err(CoreError::ProcessFailed(
            "Target is not the sole foreground application".into(),
        ));
    }
    Ok(())
}

fn field<'a>(line: &'a str, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        line.split_once(key)
            .map(|(_, v)| v.trim_start_matches([' ', '\t', ':', '=']))
    })
}

fn number(line: &str, keys: &[&str]) -> Option<f64> {
    let raw = field(line, keys)?
        .split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')
        .next()?;
    raw.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn unsigned(line: &str, keys: &[&str]) -> Option<u64> {
    number(line, keys).filter(|v| *v >= 0.).map(|v| v as u64)
}

fn token(line: &str, keys: &[&str]) -> Option<String> {
    let raw = field(line, keys)?;
    let value = raw
        .trim_start_matches(['"', '\''])
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | ')' | ']' | '}' | '"' | '\''))
        .next()?
        .trim();
    (!value.is_empty()).then(|| value.chars().take(96).collect())
}

fn parse_step(line: &str, kind: &str, id: Option<u64>, depth: usize) -> Option<GraphicsStep> {
    let rect = field(
        line,
        &[
            "innerAbsDrawRect:",
            "dstRect",
            "absRect",
            "drawRect",
            "bounds",
            "rect=",
        ],
    )
    .and_then(UiRect::parse)?;
    let rect = if line.contains("innerAbsDrawRect:") {
        UiRect {
            left: rect.left,
            top: rect.top,
            right: rect.left.saturating_add(rect.right),
            bottom: rect.top.saturating_add(rect.bottom),
        }
    } else {
        rect
    };
    if rect.width() == 0 || rect.height() == 0 {
        return None;
    }
    let name = match id {
        Some(id) => format!("{kind} #{}", id as u32),
        None => line
            .split([' ', '(', '[', ':'])
            .next()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect(),
    };
    if name.is_empty() {
        return None;
    }
    let shader = token(line, &["shaderName", "shader=", "shader:", "programName"]);
    let pipeline = token(line, &["pipelineName", "pipeline=", "pipeline:"]);
    Some(GraphicsStep {
        name,
        depth,
        rect,
        duration_ms: number(line, &["durationMs", "costMs", "elapsedMs"]).filter(|v| *v >= 0.),
        texture_bytes: unsigned(line, &["textureBytes"]),
        framebuffer_bytes: unsigned(line, &["framebufferBytes"]),
        start_ms: number(line, &["startMs", "beginMs", "offsetMs"]).filter(|v| *v >= 0.),
        shader,
        pipeline,
        vertex_count: unsigned(line, &["vertexCount", "vertexCnt", "vertices"]).map(|v| v as u32),
        triangle_count: unsigned(line, &["triangleCount", "triangleCnt", "triangles"])
            .map(|v| v as u32),
    })
}

/// Parse RenderService lines for one target application. The first event's
/// depth becomes zero; children are relative to the matched owner.
pub(crate) fn render_steps(raw: &str, bundle: &str, pid: Option<u32>) -> Vec<GraphicsStep> {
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
            let base = *owner.get_or_insert(depth);
            if let Some(step) = parse_step(content, kind, Some(id), depth.saturating_sub(base) / 2)
            {
                steps.push(step);
            }
            continue;
        }
        if owner.is_some_and(|base| depth <= base) || content.contains("SurfaceNode") {
            owner = None;
        }
        if target.is_match(content) {
            owner = Some(depth);
        }
        let Some(base) = owner else { continue };
        if let Some(step) = parse_step(content, "", None, depth.saturating_sub(base)) {
            steps.push(step);
        }
    }
    steps
}

fn union_rect(a: Option<UiRect>, b: UiRect) -> UiRect {
    match a {
        None => b,
        Some(a) => UiRect {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        },
    }
}

fn draw_call(step: &GraphicsStep, depth: usize) -> GraphicsDrawCall {
    GraphicsDrawCall {
        name: step.name.clone(),
        depth,
        rect: Some(step.rect),
        duration_ms: step.duration_ms,
        texture_bytes: step.texture_bytes,
        framebuffer_bytes: step.framebuffer_bytes,
        shader: step.shader.clone(),
        pipeline: step.pipeline.clone(),
        vertex_count: step.vertex_count,
        triangle_count: step.triangle_count,
    }
}

fn build_passes(
    steps: &[GraphicsStep],
    layout_only: bool,
) -> (Vec<GraphicsRenderPass>, Vec<GraphicsDrawCall>) {
    if steps.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let base = steps.iter().map(|s| s.depth).min().unwrap_or(0);
    let mut groups: Vec<Vec<&GraphicsStep>> = Vec::new();
    let roots: Vec<&GraphicsStep> = steps.iter().filter(|s| s.depth == base).collect();
    let nested = steps.iter().any(|s| s.depth > base);
    if !layout_only && nested && roots.len() > 1 {
        for step in steps {
            if step.depth == base || groups.is_empty() {
                groups.push(Vec::new());
            }
            if let Some(group) = groups.last_mut() {
                group.push(step);
            }
        }
    } else {
        groups.push(steps.iter().collect());
    }
    let mut passes = Vec::new();
    let mut all_calls = Vec::new();
    for group in groups {
        let Some(first) = group.first() else {
            continue;
        };
        let mut rect = None;
        let mut duration: Option<f64> = None;
        let mut start = first.start_ms;
        let mut draw_calls = Vec::new();
        for &step in &group {
            rect = Some(union_rect(rect, step.rect));
            duration = Some(duration.unwrap_or(0.).max(step.duration_ms.unwrap_or(0.)));
            if start.is_none() {
                start = step.start_ms;
            }
            let call = draw_call(step, step.depth.saturating_sub(first.depth));
            all_calls.push(call.clone());
            draw_calls.push(call);
        }
        let duration = duration.filter(|v| *v > 0.);
        passes.push(GraphicsRenderPass {
            name: first.name.clone(),
            kind: if layout_only {
                Some(GraphicsPassKind::Layout)
            } else {
                Some(GraphicsPassKind::Render)
            },
            rect,
            start_ms: start,
            duration_ms: duration,
            draw_calls,
        });
    }
    (passes, all_calls)
}

fn collect_resources(
    steps: &[GraphicsStep],
    passes: &[GraphicsRenderPass],
    layout_only: bool,
    screen: (u32, u32),
) -> Vec<GraphicsResource> {
    let mut resources = Vec::new();
    for step in steps {
        if step.texture_bytes.is_some()
            || step.name.contains("Image")
            || step.name.contains("Texture")
        {
            resources.push(GraphicsResource {
                kind: Some(GraphicsResourceKind::Texture),
                name: format!("{} texture", step.name),
                width: None,
                height: None,
                format: None,
                bytes: step.texture_bytes,
                rect: Some(step.rect),
                detail: Some(step.name.clone()),
            });
        }
        if let Some(shader) = &step.shader {
            resources.push(GraphicsResource {
                kind: Some(GraphicsResourceKind::Shader),
                name: shader.clone(),
                width: None,
                height: None,
                format: None,
                bytes: None,
                rect: None,
                detail: step.pipeline.clone(),
            });
        } else if let Some(pipeline) = &step.pipeline {
            resources.push(GraphicsResource {
                kind: Some(GraphicsResourceKind::Shader),
                name: pipeline.clone(),
                width: None,
                height: None,
                format: None,
                bytes: None,
                rect: None,
                detail: Some(step.name.clone()),
            });
        }
    }
    if !layout_only {
        let bytes = steps
            .iter()
            .filter_map(|s| s.framebuffer_bytes)
            .reduce(|a, b| a.saturating_add(b));
        let rect = passes
            .iter()
            .filter_map(|p| p.rect)
            .reduce(|a, b| union_rect(Some(a), b));
        resources.push(GraphicsResource {
            kind: Some(GraphicsResourceKind::Framebuffer),
            name: "Main framebuffer".into(),
            width: (screen.0 > 0).then_some(screen.0),
            height: (screen.1 > 0).then_some(screen.1),
            format: None,
            bytes,
            rect,
            detail: Some(passes.first().map(|p| p.name.clone()).unwrap_or_default()),
        });
    }
    resources
}

fn counter(
    kind: GraphicsCounterKind,
    unit: &str,
    value: Option<f64>,
    budget: Option<f64>,
) -> GraphicsCounter {
    GraphicsCounter {
        kind: Some(kind),
        unit: unit.into(),
        value: value.filter(|v| v.is_finite()),
        budget,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_counters(
    frame_time_ms: Option<f64>,
    gpu_time_ms: Option<f64>,
    gpu_power_mw: Option<f64>,
    steps: &[GraphicsStep],
    layout_only: bool,
    draw_calls: usize,
) -> Vec<GraphicsCounter> {
    fn sum(values: impl Iterator<Item = u64>) -> Option<u64> {
        values.reduce(|a, b| a.saturating_add(b))
    }
    let triangles = sum(steps.iter().filter_map(|s| s.triangle_count.map(u64::from)));
    let vertices = sum(steps.iter().filter_map(|s| s.vertex_count.map(u64::from)));
    let textures = sum(steps.iter().filter_map(|s| s.texture_bytes));
    let framebuffers = sum(steps.iter().filter_map(|s| s.framebuffer_bytes));
    let draw_calls = (!layout_only).then_some(draw_calls as f64);
    [
        counter(
            GraphicsCounterKind::FrameTime,
            "ms",
            frame_time_ms,
            Some(16.6),
        ),
        counter(GraphicsCounterKind::GpuTime, "ms", gpu_time_ms, Some(16.6)),
        counter(GraphicsCounterKind::GpuPower, "mW", gpu_power_mw, None),
        counter(GraphicsCounterKind::DrawCalls, "count", draw_calls, None),
        counter(
            GraphicsCounterKind::Triangles,
            "count",
            triangles.map(|v| v as f64),
            None,
        ),
        counter(
            GraphicsCounterKind::Vertices,
            "count",
            vertices.map(|v| v as f64),
            None,
        ),
        counter(
            GraphicsCounterKind::TextureMemory,
            "B",
            textures.map(|v| v as f64),
            None,
        ),
        counter(
            GraphicsCounterKind::FramebufferMemory,
            "B",
            framebuffers.map(|v| v as f64),
            None,
        ),
    ]
    .to_vec()
}

fn parse_frame_times(raw: &str) -> (Option<f64>, Option<f64>) {
    let frame = number(
        raw,
        &[
            "frameTimeMs",
            "frameDurationMs",
            "totalFrameMs",
            "presentTimeMs",
        ],
    )
    .filter(|v| *v >= 0.);
    let gpu =
        number(raw, &["gpuTimeMs", "gpuDurationMs", "renderGpuMs", "gpuMs"]).filter(|v| *v >= 0.);
    (frame, gpu)
}

struct ParsedFrame {
    steps: Vec<GraphicsStep>,
    frame_time_ms: Option<f64>,
    gpu_time_ms: Option<f64>,
}

fn parse(raw: &str, bundle: &str, pid: Option<u32>) -> ParsedFrame {
    let (frame_time_ms, gpu_time_ms) = parse_frame_times(raw);
    ParsedFrame {
        steps: render_steps(raw, bundle, pid),
        frame_time_ms,
        gpu_time_ms,
    }
}

fn screen_bounds(steps: &[GraphicsStep], width: u32, height: u32) -> bool {
    let (w, h) = (i64::from(width), i64::from(height));
    steps.iter().all(|s| {
        let r = s.rect;
        r.left >= 0 && r.top >= 0 && i64::from(r.right) <= w && i64::from(r.bottom) <= h
    })
}

#[allow(clippy::too_many_arguments)]
fn finish_frame(
    parsed: ParsedFrame,
    snapshot: open_deveco_core::UiInspectorSnapshot,
    layout_only: bool,
    mut steps: Vec<GraphicsStep>,
    settings: Option<&GraphicsProfilerPreferences>,
    gpu_power_mw: Option<f64>,
    frame_index: u32,
    cancelled: &AtomicBool,
) -> CoreResult<GraphicsFrameCapture> {
    if steps.is_empty() && layout_only {
        steps = snapshot
            .nodes
            .iter()
            .filter(|n| n.visible)
            .filter_map(|n| {
                Some(GraphicsStep {
                    name: n.widget_type.clone(),
                    depth: n.depth,
                    rect: n.rect.filter(|r| !r.is_empty())?,
                    ..Default::default()
                })
            })
            .collect();
    }
    if steps.is_empty() || snapshot.screen_width == 0 || snapshot.screen_height == 0 {
        return Err(CoreError::ProcessFailed("Empty render tree".into()));
    }
    let (passes, draw_calls) = build_passes(&steps, layout_only);
    let resources = collect_resources(
        &steps,
        &passes,
        layout_only,
        (snapshot.screen_width, snapshot.screen_height),
    );
    let counters = build_counters(
        parsed.frame_time_ms,
        parsed.gpu_time_ms,
        gpu_power_mw,
        &steps,
        layout_only,
        draw_calls.len(),
    );
    let buffer_access_ok = settings
        .filter(|s| s.verify_buffer_access && !layout_only)
        .map(|_| screen_bounds(&steps, snapshot.screen_width, snapshot.screen_height));
    // Keep memory bounded if a device reports an unexpectedly large tree.
    if steps.len() > 4096 {
        return Err(CoreError::ProcessFailed("Render tree too large".into()));
    }
    check_cancel(cancelled)?;
    Ok(GraphicsFrameCapture {
        snapshot,
        layout_only,
        steps,
        frame_index,
        captured_at_ms: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or_default(),
        frame_time_ms: parsed.frame_time_ms,
        gpu_time_ms: parsed.gpu_time_ms,
        gpu_power_mw,
        buffer_access_ok,
        render_passes: passes,
        draw_calls,
        resources,
        counters,
    })
}

fn capture_once(
    device: &dyn DeviceService,
    id: &str,
    bundle: &str,
    cancel: &AtomicBool,
    settings: Option<&GraphicsProfilerPreferences>,
    frame_index: u32,
) -> CoreResult<GraphicsFrameCapture> {
    // A device call can block. Don't start the next one after Cancel.
    check_cancel(cancel)?;
    ensure_owner(device, id, bundle)?;
    check_cancel(cancel)?;
    let pid = device.resolve_pid(id, bundle)?;
    check_cancel(cancel)?;
    let tree = device.render_tree(id);
    check_cancel(cancel)?;
    let snapshot = super::quality::scoped_page(device.capture_ui_inspector(id)?, bundle)?;
    check_cancel(cancel)?;
    ensure_owner(device, id, bundle)?;
    check_cancel(cancel)?;
    let layout_only = tree
        .as_deref()
        .map(|raw| render_steps(raw, bundle, pid).is_empty())
        .unwrap_or(true);
    let parsed = match tree {
        Ok(raw) => parse(&raw, bundle, pid),
        Err(_) => ParsedFrame {
            steps: Vec::new(),
            frame_time_ms: None,
            gpu_time_ms: None,
        },
    };
    let steps = parsed.steps.clone();
    let gpu_power_mw = match pid {
        Some(pid) => {
            check_cancel(cancel)?;
            let target = ProfileTarget {
                device_id: id.to_owned(),
                bundle_name: bundle.to_owned(),
                pid: Some(pid),
                kind: ProfileSampleKind::Energy,
            };
            device
                .sample_energy(&target, cancel)
                .ok()
                .and_then(|reading| reading.gpu_mw)
        }
        None => None,
    };
    finish_frame(
        parsed,
        snapshot,
        layout_only,
        steps,
        settings,
        gpu_power_mw,
        frame_index,
        cancel,
    )
}

/// AppAnalyzer single-frame capture, preserving its existing contract.
pub(crate) fn capture(
    device: &dyn DeviceService,
    id: &str,
    bundle: &str,
    cancel: &AtomicBool,
) -> CoreResult<GraphicsFrameCapture> {
    capture_once(device, id, bundle, cancel, None, 0)
}

/// Standalone Graphics Profiler capture. Honors the configured frame count,
/// buffer verification and foreground-owner checks.
pub(crate) fn capture_frames(
    device: &dyn DeviceService,
    id: &str,
    bundle: &str,
    settings: &GraphicsProfilerPreferences,
    cancel: &AtomicBool,
) -> CoreResult<Vec<GraphicsFrameCapture>> {
    settings
        .validate()
        .map_err(|error| CoreError::InvalidInput(error.to_owned()))?;
    let count = settings.effective_count();
    let mut frames = Vec::with_capacity(count);
    for index in 0..count {
        check_cancel(cancel)?;
        match capture_once(device, id, bundle, cancel, Some(settings), index as u32) {
            Ok(frame) => frames.push(frame),
            Err(_) if !frames.is_empty() => break,
            Err(error) => return Err(error),
        }
    }
    Ok(frames)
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
    use open_deveco_core::{DeviceInfo, DeviceInput, UiInspectorNode, energy::EnergyReading};

    fn sample() -> open_deveco_core::UiInspectorSnapshot {
        let node = UiInspectorNode {
            widget_type: "Button".into(),
            clickable: true,
            visible: true,
            text: "save".into(),
            rect: UiRect::parse("[0,0][95,96]"),
            ..Default::default()
        };
        open_deveco_core::UiInspectorSnapshot {
            nodes: vec![node],
            screen_width: 128,
            screen_height: 128,
            screenshot_png: Some(vec![71, 39, 83]),
            ..Default::default()
        }
    }

    #[derive(Default)]
    struct MockDevice {
        tree: String,
        energy: Option<f64>,
        abandoned: AtomicBool,
        screenshots: std::sync::atomic::AtomicUsize,
    }

    impl DeviceService for MockDevice {
        fn name(&self) -> &'static str {
            "graphics-mock"
        }
        fn list_devices(&self) -> CoreResult<Vec<DeviceInfo>> {
            Ok(Vec::new())
        }
        fn install_package(&self, _: &str, _: &std::path::Path) -> CoreResult<()> {
            unreachable!()
        }
        fn foreground_bundle(&self, _: &str) -> CoreResult<String> {
            Ok("org.demo".into())
        }
        fn resolve_pid(&self, _: &str, _: &str) -> CoreResult<Option<u32>> {
            Ok(Some(7))
        }
        fn render_tree(&self, _: &str) -> CoreResult<String> {
            Ok(self.tree.clone())
        }
        fn capture_ui_inspector(
            &self,
            _: &str,
        ) -> CoreResult<open_deveco_core::UiInspectorSnapshot> {
            self.screenshots.fetch_add(1, Ordering::Relaxed);
            Ok(sample())
        }
        fn sample_energy(
            &self,
            target: &ProfileTarget,
            _: &AtomicBool,
        ) -> CoreResult<EnergyReading> {
            assert_eq!(target.kind, ProfileSampleKind::Energy);
            Ok(EnergyReading {
                gpu_mw: self.energy,
                ..Default::default()
            })
        }
        fn send_device_input(&self, _: &str, _: DeviceInput) -> CoreResult<()> {
            unreachable!()
        }
    }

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

    #[test]
    fn graphics_profiler_captures_passes_resources_counters_and_availability() {
        let mut device = MockDevice {
            tree: "SurfaceNode [org.demo] bounds=[0,0][128,128]\n  CanvasNode dstRect=[0,0][120,100] durationMs=2.5 startMs=1.0 shaderName=ui.vs pipelineName=ui.pipe vertexCount=40 triangleCount=20 textureBytes=4096 framebufferBytes=8192\n  DrawRect dstRect=[10,10][60,60] durationMs=1.0\n  RenderPass frameTimeMs=16.2 gpuTimeMs=7.5".into(),
            energy: Some(54.),
            ..Default::default()
        };
        let mut settings = GraphicsProfilerPreferences {
            capture_count: 2,
            verify_buffer_access: true,
            ..Default::default()
        };
        let frames = capture_frames(&device, "dev", "org.demo", &settings, &false.into())
            .expect("graphics frames");
        assert_eq!(frames.len(), 2);
        assert_eq!(device.screenshots.load(Ordering::Relaxed), 2);
        let frame = &frames[0];
        assert_eq!(frame.frame_index, 0);
        assert_eq!(frame.frame_time_ms, Some(16.2));
        assert_eq!(frame.gpu_time_ms, Some(7.5));
        assert_eq!(frame.gpu_power_mw, Some(54.));
        assert_eq!(frame.buffer_access_ok, Some(true));
        assert!(!frame.layout_only);
        assert!(!frame.render_passes.is_empty());
        assert!(!frame.draw_calls.is_empty());
        assert!(
            frame
                .resources
                .iter()
                .any(|r| r.kind == Some(GraphicsResourceKind::Texture) && r.bytes == Some(4096))
        );
        assert!(
            frame
                .resources
                .iter()
                .any(|r| r.kind == Some(GraphicsResourceKind::Shader) && r.name == "ui.vs")
        );
        assert!(frame.resources.iter().any(|r| {
            r.kind == Some(GraphicsResourceKind::Framebuffer) && r.bytes == Some(8192)
        }));
        let value = |kind| {
            frame
                .counters
                .iter()
                .find(|c| c.kind == Some(kind))
                .and_then(|c| c.value)
        };
        assert_eq!(value(GraphicsCounterKind::GpuPower), Some(54.));
        assert_eq!(value(GraphicsCounterKind::DrawCalls), Some(3.));
        assert_eq!(value(GraphicsCounterKind::Triangles), Some(20.));
        assert_eq!(value(GraphicsCounterKind::TextureMemory), Some(4096.));
        settings.capture_count = 0;
        assert!(capture_frames(&device, "dev", "org.demo", &settings, &false.into()).is_err());
        device.tree.clear();
        device.energy = None;
        let layout = capture_frames(
            &device,
            "dev",
            "org.demo",
            &GraphicsProfilerPreferences::default(),
            &false.into(),
        )
        .unwrap();
        assert!(layout[0].layout_only);
        assert!(
            layout[0]
                .counters
                .iter()
                .find(|c| c.kind == Some(GraphicsCounterKind::GpuTime))
                .unwrap()
                .value
                .is_none()
        );
        assert_eq!(
            layout[0]
                .counters
                .iter()
                .find(|c| c.kind == Some(GraphicsCounterKind::DrawCalls))
                .unwrap()
                .value,
            None
        );
        assert_eq!(layout[0].buffer_access_ok, None);
    }

    #[test]
    fn capture_cancels_between_device_commands_and_skips_screenshot() {
        let device = MockDevice {
            tree: "SurfaceNode [org.demo] bounds=[0,0][128,128]\n  CanvasNode dstRect=[0,0][10,10]"
                .into(),
            abandoned: AtomicBool::new(true),
            ..Default::default()
        };
        let result = capture_frames(
            &device,
            "dev",
            "org.demo",
            &GraphicsProfilerPreferences::default(),
            &device.abandoned,
        );
        assert!(result.is_err());
        assert_eq!(device.screenshots.load(Ordering::Relaxed), 0);
    }
}

//! Despite its .csv extension, uiRecord writes one JSON object per event.
//! No device-provided command, key code, path, text, or widget data is retained.
use super::*;
use serde_json::Value;

pub(super) struct Gesture {
    action: &'static str,
    from: (u32, u32),
    to: Option<(u32, u32)>,
    velocity: Option<u32>,
}
impl Gesture {
    pub(super) fn args(&self) -> String {
        let mut args = format!("{} {} {}", self.action, self.from.0, self.from.1);
        if let Some((x, y)) = self.to {
            args.push_str(&format!(" {x} {y}"));
            if let Some(v) = self.velocity {
                args.push_str(&format!(" {v}"));
            }
        }
        args
    }
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn coordinate(v: &Value, bound: u32, end: bool) -> CoreResult<u32> {
    // The recorder serializes an end coordinate at the screen edge as "".
    if end && v.as_str() == Some("") {
        return Ok(0);
    }
    number(v)
        .filter(|n| *n >= 0. && n.round() < bound as f64)
        .map(|n| n.round() as u32)
        .ok_or_else(|| invalid("Invalid or out-of-bounds UI recording coordinates"))
}

pub(super) fn parse(data: &str, target: &Target) -> CoreResult<Vec<Gesture>> {
    let mut steps = Vec::new();
    if data.len() > 1024 * 1024 {
        return Err(invalid("UI recording exceeds 1 MiB"));
    }
    for (i, row) in data.lines().enumerate() {
        if i == 0 && row.starts_with("windowBounds,") {
            continue;
        }
        if steps.len() >= 256 {
            return Err(invalid("UI recording exceeds 256 actions"));
        }
        let event: Value =
            serde_json::from_str(row).map_err(|_| invalid("Unrecognized UI recording format"))?;
        if event["EVENT_TYPE"] != "pointer" || number(&event["fingerNumber"]) != Some(1.) {
            return Err(invalid(
                "Only single-finger pointer gestures can be replayed",
            ));
        }
        if event["BUNDLE"]
            .as_str()
            .is_some_and(|app| !app.is_empty() && app != target.bundle)
        {
            return Err(invalid(
                "Recording contains input for a different application",
            ));
        }
        let list = event["fingerList"]
            .as_array()
            .filter(|f| f.len() == 1)
            .ok_or_else(|| invalid("Invalid UI recording pointer data"))?;
        let finger = &list[0];
        let point = |x: &str, y: &str, end: bool| -> CoreResult<_> {
            Ok((
                coordinate(&finger[x], target.width, end)?,
                coordinate(&finger[y], target.height, end)?,
            ))
        };
        let from = point("X_POSI", "Y_POSI", false)?;
        let (action, stroke) = match event["OP_TYPE"].as_str() {
            Some("click") => ("click", false),
            Some("longClick") => ("longClick", false),
            Some("doubleClick") => ("doubleClick", false),
            Some("swipe") => ("swipe", true),
            Some("drag") => ("drag", true),
            Some("fling") => ("fling", true),
            _ => return Err(invalid("Unsupported UI recording gesture")),
        };
        let to = stroke
            .then(|| point("X2_POSI", "Y2_POSI", true))
            .transpose()?;
        if to == Some(from) {
            return Err(invalid("Invalid UI recording stroke"));
        }
        let velocity = number(&event["VELO"])
            .filter(|n| (200.0..=40000.0).contains(n))
            .map(|n| n.round() as u32);
        steps.push(Gesture {
            action,
            from,
            to,
            velocity,
        });
    }
    if steps.is_empty() {
        return Err(invalid("No UI gestures were recorded"));
    }
    Ok(steps)
}

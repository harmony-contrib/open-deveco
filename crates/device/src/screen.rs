//! Screen Mirroring. Keep a single frame in flight and encode recordings
//! incrementally on the caller's worker. Full resolution screenshots are
//! independent of the scaled display stream.
mod video;
use crate::{debug::device, hdc, inspector::capture_image};
use image::{Delay, DynamicImage, Frame, codecs::gif::GifEncoder};
use open_deveco_core::{
    CoreError, CoreResult, DeviceInput as Input, DeviceKey, DeviceScreen as Screen,
    ToolchainSettings as Settings,
};
use std::{
    io::{BufWriter, Cursor, Write},
    path::Path,
    time::{Duration, Instant},
};

fn failed(e: impl ToString) -> CoreError {
    CoreError::ProcessFailed(e.to_string())
}

fn frame(image: &DynamicImage, width: u32, height: u32) -> CoreResult<Screen> {
    let mut png = Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(failed)?;
    Ok(Screen {
        png: png.into_inner(),
        width,
        height,
    })
}

pub(super) fn capture(tc: &Settings, id: &str) -> CoreResult<Screen> {
    device(id)?;
    let image = capture_image(&hdc::resolve_hdc(tc)?, id)?;
    frame(&image, image.width(), image.height())
}

pub(super) fn save(path: &Path, screen: Screen) -> CoreResult<Screen> {
    let mut tmp =
        tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))).map_err(failed)?;
    tmp.write_all(&screen.png).map_err(failed)?;
    tmp.persist(path).map_err(failed)?;
    Ok(screen)
}

pub(super) fn mirror(
    tc: &Settings,
    id: &str,
    recording: Option<&Path>,
    present: &mut dyn FnMut(Screen) -> bool,
) -> CoreResult<()> {
    device(id)?;
    let hdc = hdc::resolve_hdc(tc)?;
    let mp4 =
        recording.is_some_and(|p| p.extension().is_some_and(|v| v.eq_ignore_ascii_case("mp4")));
    if let Some(p) = recording
        && !mp4
        && !p.extension().is_some_and(|v| v.eq_ignore_ascii_case("gif"))
    {
        return Err(CoreError::InvalidInput("Choose a .gif or .mp4 file".into()));
    }
    let mut source = video::Source::configured(&hdc, id)?;
    let mut file = recording
        .map(|path| tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))))
        .transpose()
        .map_err(failed)?;
    {
        let mut recorder = file
            .as_ref()
            .filter(|_| mp4)
            .map(|f| video::Recorder::start(f.path()))
            .transpose()?;
        let mut writer = file.as_mut().filter(|_| !mp4).map(BufWriter::new);
        let mut gif = writer.as_mut().map(|w| GifEncoder::new_with_speed(w, 15));
        let mut last = Instant::now();
        let mut canvas = None;
        loop {
            let start = Instant::now();
            let raw = match &mut source {
                Some(stream) => stream.next()?,
                None => capture_image(&hdc, id)?,
            };
            let (width, height) = (raw.width(), raw.height());
            let scaled = if width.max(height) > 960 {
                raw.thumbnail(960, 960)
            } else {
                raw
            };
            let keep = present(frame(&scaled, width, height)?);
            if gif.is_some() || recorder.is_some() {
                let (w, h) = *canvas.get_or_insert((scaled.width(), scaled.height()));
                let delay = Delay::from_saturating_duration(last.elapsed());
                last = Instant::now();
                let mut raster = image::RgbaImage::new(w, h);
                let img = if scaled.width() > w || scaled.height() > h {
                    scaled.thumbnail(w, h)
                } else {
                    scaled
                };
                image::imageops::overlay(
                    &mut raster,
                    &img.to_rgba8(),
                    i64::from((w - img.width()) / 2),
                    i64::from((h - img.height()) / 2),
                );
                if let Some(enc) = gif.as_mut() {
                    enc.encode_frame(Frame::from_parts(raster, 0, 0, delay))
                        .map_err(failed)?;
                } else if let Some(rec) = recorder.as_mut() {
                    rec.push(frame(&DynamicImage::ImageRgba8(raster), w, h)?.png)?;
                }
            }
            if !keep {
                break;
            }
            let interval = if source.is_some() { 33 } else { 200 };
            std::thread::sleep(Duration::from_millis(interval).saturating_sub(start.elapsed()));
        }
        drop(source);
        if let Some(r) = recorder {
            r.finish()?;
        }
        drop(gif);
        if let Some(mut w) = writer {
            w.flush().map_err(failed)?;
        }
    }
    if let (Some(file), Some(path)) = (file, recording) {
        file.persist(path).map_err(failed)?;
    }
    Ok(())
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn key_token(key: DeviceKey) -> Option<&'static str> {
    Some(match key {
        DeviceKey::Back => "Back",
        DeviceKey::Home => "Home",
        DeviceKey::Recent => "2210",
        DeviceKey::Power => "Power",
        DeviceKey::VolumeUp => "16",
        DeviceKey::VolumeDown => "17",
        DeviceKey::Rotate => return None,
        DeviceKey::Enter => "2054",
        DeviceKey::Backspace => "2055",
        DeviceKey::Delete => "2071",
        DeviceKey::Tab => "2049",
        DeviceKey::Escape => "2070",
        DeviceKey::Space => "2050",
        DeviceKey::Up => "2012",
        DeviceKey::Down => "2013",
        DeviceKey::Left => "2014",
        DeviceKey::Right => "2015",
    })
}

fn input_commands(input: &Input) -> CoreResult<Vec<(String, bool)>> {
    let mut cmds = Vec::new();
    match input {
        Input::Pinch {
            center: (x, y),
            percent,
        } => {
            // The guest's touchpad injector uses a separate command family.
            if *x == 0 || *y <= 200 || !(1..=500).contains(percent) {
                return Err(CoreError::InvalidInput("Unsupported touchpad pinch".into()));
            }
            cmds.push((format!("-p {x} {y} {percent}"), true));
        }
        Input::LongPress(x, y) => cmds.push((format!("longClick {x} {y}"), true)),
        Input::Tap(x, y) => cmds.push((format!("click {x} {y}"), true)),
        Input::Swipe {
            from: (a, b),
            to: (x, y),
        } => cmds.push((format!("swipe {a} {b} {x} {y}"), true)),
        Input::Back => cmds.push(("keyEvent Back".into(), true)),
        Input::Home => cmds.push(("keyEvent Home".into(), true)),
        Input::Key(key) => {
            let token = key_token(*key).ok_or_else(|| {
                CoreError::InvalidInput("Rotate requires a local emulator control".into())
            })?;
            cmds.push((format!("keyEvent {token}"), true));
        }
        Input::Text(raw) => {
            let normalized = raw
                .replace("\r\n", "\n")
                .replace('\r', "\n")
                .replace('\0', "");
            if normalized.is_empty() {
                return Ok(cmds);
            }
            let parts: Vec<&str> = normalized.split('\n').collect();
            for (idx, part) in parts.iter().enumerate() {
                if !part.is_empty() {
                    cmds.push((format!("text {}", shell_quote(part)), false));
                }
                if idx + 1 < parts.len() {
                    cmds.push(("keyEvent 2054".into(), true));
                }
            }
        }
    }
    Ok(cmds)
}

pub(super) fn input(tc: &Settings, id: &str, input: Input) -> CoreResult<()> {
    device(id)?;
    let cmds = input_commands(&input)?;
    if cmds.is_empty() {
        return Ok(());
    }
    let hdc = hdc::resolve_hdc(tc)?;
    for (expr, check_stdout) in cmds {
        if matches!(input, Input::Pinch { .. }) {
            let script = format!("uinput -P {expr} && echo __ode_pinch");
            let out = hdc::exec_hdc_shell(&hdc, id, &[&script], true)?;
            if !out.trim_end().ends_with("__ode_pinch") {
                return Err(failed(out.trim()));
            }
        } else {
            hdc::exec_hdc_shell(&hdc, id, &["uitest", "uiInput", &expr], check_stdout)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_device_keys_and_escapes_text_safely() {
        let pinch = |x, y, percent| {
            input_commands(&Input::Pinch {
                center: (x, y),
                percent,
            })
        };
        assert_eq!(
            pinch(500, 400, 120).unwrap(),
            vec![("-p 500 400 120".into(), true)]
        );
        assert!(pinch(500, 200, 120).is_err());
        assert!(pinch(0, 400, 120).is_err());
        assert!(pinch(500, 400, 501).is_err());
        assert_eq!(
            input_commands(&Input::Key(DeviceKey::Backspace)).unwrap(),
            vec![("keyEvent 2055".into(), true)]
        );
        assert_eq!(
            input_commands(&Input::Key(DeviceKey::Recent)).unwrap(),
            vec![("keyEvent 2210".into(), true)]
        );
        assert_eq!(
            input_commands(&Input::Text("a'b; $(id)\r\nnext".into())).unwrap(),
            vec![
                ("text 'a'\\''b; $(id)'".into(), false),
                ("keyEvent 2054".into(), true),
                ("text 'next'".into(), false),
            ]
        );
        assert!(
            input_commands(&Input::Text("\0".into()))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            input_commands(&Input::LongPress(7, 41)).unwrap(),
            vec![("longClick 7 41".into(), true)]
        );
        assert!(input_commands(&Input::Key(DeviceKey::Rotate)).is_err());
    }
}

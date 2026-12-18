//! Screen Mirroring. Keep a single frame in flight and encode recordings
//! incrementally on the caller's worker. Full resolution screenshots are
//! independent of the scaled display stream.
use crate::{debug::device, hdc, inspector::capture_image};
use image::{Delay, DynamicImage, Frame, codecs::gif::GifEncoder};
use open_deveco_core::{
    CoreError, CoreResult, DeviceInput as Input, DeviceScreen as Screen,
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
    let mut file = recording
        .map(|path| tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new("."))))
        .transpose()
        .map_err(failed)?;
    {
        let mut writer = file.as_mut().map(BufWriter::new);
        let mut gif = writer.as_mut().map(|w| GifEncoder::new_with_speed(w, 15));
        let mut last = Instant::now();
        let mut canvas = None;
        loop {
            let start = Instant::now();
            let raw = capture_image(&hdc, id)?;
            let (width, height) = (raw.width(), raw.height());
            let scaled = if width.max(height) > 960 {
                raw.thumbnail(960, 960)
            } else {
                raw
            };
            let keep = present(frame(&scaled, width, height)?);
            if let Some(enc) = gif.as_mut() {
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
                enc.encode_frame(Frame::from_parts(raster, 0, 0, delay))
                    .map_err(failed)?;
            }
            if !keep {
                break;
            }
            std::thread::sleep(Duration::from_millis(200).saturating_sub(start.elapsed()));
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

pub(super) fn input(tc: &Settings, id: &str, input: Input) -> CoreResult<()> {
    device(id)?;
    let expr = match input {
        Input::Tap(x, y) => format!("click {x} {y}"),
        Input::Swipe {
            from: (a, b),
            to: (x, y),
        } => format!("swipe {a} {b} {x} {y}"),
        Input::Back => "keyEvent Back".into(),
        Input::Home => "keyEvent Home".into(),
    };
    hdc::exec_hdc_shell(
        &hdc::resolve_hdc(tc)?,
        id,
        &["uitest", "uiInput", &expr],
        true,
    )?;
    Ok(())
}

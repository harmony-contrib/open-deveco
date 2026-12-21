//! User-provided video tools run on the host. A single frame in flight
//! provides backpressure. Shutdown/timeout kills and reaps the owned child.
use super::*;
use std::{
    io::{Read, Seek},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

const TIMEOUT: Duration = Duration::from_secs(8);
struct Process {
    child: Child,
    errors: std::fs::File,
}
impl Process {
    fn spawn(cmd: &mut Command) -> CoreResult<Self> {
        let errors = tempfile::tempfile().map_err(failed)?;
        let child = cmd
            .stderr(errors.try_clone().map_err(failed)?)
            .spawn()
            .map_err(failed)?;
        Ok(Self { child, errors })
    }
    fn detail(&mut self, err: impl ToString) -> CoreError {
        let mut bytes = Vec::new();
        if self
            .errors
            .rewind()
            .and_then(|_| (&mut self.errors).take(2048).read_to_end(&mut bytes))
            .is_ok()
            && !bytes.is_empty()
        {
            return failed(format!(
                "{} · {}",
                err.to_string(),
                String::from_utf8_lossy(&bytes).trim()
            ));
        }
        failed(err)
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Use presentation times from the capture clock, including slow screenshot
/// providers. FFmpeg only writes into an owned temporary file.
pub(super) struct Recorder {
    process: Process,
    input: Sender<Vec<u8>>,
    written: Receiver<std::io::Result<()>>,
}
impl Recorder {
    pub(super) fn start(destination: &Path) -> CoreResult<Self> {
        let ffmpeg = crate::emulator::executable("ffmpeg", &[]).ok_or_else(|| {
            failed("MP4 recording requires FFmpeg. Install FFmpeg or choose a .gif file.")
        })?;
        let mut process = Process::spawn(
            Command::new(ffmpeg)
                .args([
                    "-loglevel",
                    "error",
                    "-nostdin",
                    "-y",
                    "-use_wallclock_as_timestamps",
                    "1",
                    "-f",
                    "image2pipe",
                    "-vcodec",
                    "png",
                    "-i",
                    "pipe:0",
                    "-an",
                    "-vf",
                    "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                    "-fps_mode",
                    "vfr",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "veryfast",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                    "-f",
                    "mp4",
                ])
                .arg(destination)
                .stdin(Stdio::piped())
                .stdout(Stdio::null()),
        )?;
        let mut stdin = process
            .child
            .stdin
            .take()
            .ok_or_else(|| failed("Cannot connect to FFmpeg"))?;
        let (input, frames) = mpsc::channel::<Vec<u8>>();
        let (ack, written) = mpsc::channel();
        thread::Builder::new()
            .name("mp4-writer".into())
            .spawn(move || {
                for png in frames {
                    let status = stdin.write_all(&png);
                    let ok = status.is_ok();
                    if ack.send(status).is_err() || !ok {
                        break;
                    }
                }
            })
            .map_err(failed)?;
        Ok(Self {
            process,
            input,
            written,
        })
    }
    pub(super) fn push(&mut self, png: Vec<u8>) -> CoreResult<()> {
        self.input
            .send(png)
            .map_err(|_| self.process.detail("Video encoder stopped"))?;
        self.written
            .recv_timeout(TIMEOUT)
            .map_err(|e| self.process.detail(e))?
            .map_err(|e| self.process.detail(e))
    }
    pub(super) fn finish(mut self) -> CoreResult<()> {
        drop(self.input);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.process.child.try_wait().map_err(failed)? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(self.process.detail(status))
                };
            }
            if Instant::now() > deadline {
                return Err(self.process.detail("Video encoder did not finish"));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

pub(super) struct Source {
    process: Process,
    frames: Receiver<CoreResult<DynamicImage>>,
}
impl Source {
    pub(super) fn configured(hdc: &Path, id: &str) -> CoreResult<Option<Self>> {
        let Some(program) = std::env::var_os("OPEN_DEVECO_MIRROR_PROVIDER") else {
            return Ok(None);
        };
        Self::open(PathBuf::from(program), hdc, id).map(Some)
    }
    fn open(program: PathBuf, hdc: &Path, id: &str) -> CoreResult<Self> {
        if !program.is_absolute() || !program.is_file() {
            return Err(failed("Choose an absolute mirror provider executable"));
        }
        let mut process = Process::spawn(
            Command::new(program)
                .arg("--hdc")
                .arg(hdc)
                .args(["--device", id])
                .stdin(Stdio::null())
                .stdout(Stdio::piped()),
        )?;
        let mut stdout = process
            .child
            .stdout
            .take()
            .ok_or_else(|| failed("Cannot read video stream"))?;
        let (tx, frames) = mpsc::sync_channel(0);
        thread::Builder::new()
            .name("mirror-stream".into())
            .spawn(move || {
                loop {
                    let result = read_frame(&mut stdout);
                    let ok = result.is_ok();
                    if tx.send(result).is_err() || !ok {
                        break;
                    }
                }
            })
            .map_err(failed)?;
        Ok(Self { process, frames })
    }
    pub(super) fn next(&mut self) -> CoreResult<DynamicImage> {
        self.frames
            .recv_timeout(TIMEOUT)
            .map_err(|e| self.process.detail(e))?
            .map_err(|e| self.process.detail(e))
    }
}

// Stream a sequence of complete PNGs (e.g. image2pipe). A corrupt length,
// oversized IHDR or truncated frame must fail before allocating a raster.
fn read_frame(input: &mut impl Read) -> CoreResult<DynamicImage> {
    const MAX: usize = 16 * 1024 * 1024;
    let mut data = vec![0; 8];
    input.read_exact(&mut data).map_err(failed)?;
    if data != b"\x89PNG\r\n\x1a\n" {
        return Err(failed("Invalid mirror frame"));
    }
    loop {
        let mut header = [0; 8];
        input.read_exact(&mut header).map_err(failed)?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        if len > MAX || data.len() + len + 12 > MAX {
            return Err(failed("Mirror frame exceeds 16 MiB"));
        }
        let first = data.len() == 8;
        if first && (&header[4..] != b"IHDR" || len != 13) {
            return Err(failed("Missing PNG header"));
        }
        data.extend_from_slice(&header);
        let offset = data.len();
        data.resize(offset + len + 4, 0);
        input.read_exact(&mut data[offset..]).map_err(failed)?;
        if first {
            let width = u32::from_be_bytes(data[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(data[20..24].try_into().unwrap());
            if width.max(height) > 8192 || width.saturating_mul(height) > 16_777_216 {
                return Err(failed("Invalid mirror dimensions"));
            }
        }
        if &header[4..] == b"IEND" {
            break;
        }
    }
    image::load_from_memory_with_format(&data, image::ImageFormat::Png).map_err(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_pipe_reads_independent_frames_and_rejects_unbounded_lengths() {
        let mut stream = Vec::new();
        for w in [9, 3] {
            stream.extend(frame(&DynamicImage::new_rgb8(w, 8), w, 8).unwrap().png);
        }
        let mut pipe = stream.as_slice();
        for w in [9, 3] {
            assert_eq!(read_frame(&mut pipe).unwrap().width(), w);
        }
        assert!(read_frame(&mut pipe).is_err());
        stream[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(read_frame(&mut stream.as_slice()).is_err());
    }
    #[test]
    #[ignore = "requires FFmpeg with libx264"]
    fn encodes_an_mp4_with_odd_sized_input() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut rec = Recorder::start(file.path()).unwrap();
        for _ in 0..5 {
            rec.push(
                frame(&DynamicImage::new_rgb8(121, 93), 121, 93)
                    .unwrap()
                    .png,
            )
            .unwrap();
            thread::sleep(Duration::from_millis(50));
        }
        rec.finish().unwrap();
        let bytes = std::fs::read(file.path()).unwrap();
        for atom in [b"ftyp", b"moov", b"mdat", b"avc1"] {
            assert!(bytes.windows(4).any(|w| w == atom));
        }
    }
}

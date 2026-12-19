//! GPX playback uses a fixed point interval independent of wall-clock changes.
use super::*;
use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Point {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: Option<f64>,
}
impl Point {
    pub(super) fn validate(self) -> CoreResult<Self> {
        if !(-90.0..=90.).contains(&self.latitude)
            || !(-180.0..=180.).contains(&self.longitude)
            || self
                .altitude
                .is_some_and(|h| !(-10000.0..=10000.).contains(&h))
        {
            return Err(invalid("Invalid GPS coordinates"));
        }
        Ok(self)
    }
}

fn parse(raw: &str) -> CoreResult<Vec<Point>> {
    let doc = roxmltree::Document::parse_with_options(
        raw,
        roxmltree::ParsingOptions {
            nodes_limit: 50000,
            ..Default::default()
        },
    )
    .map_err(failed)?;
    let root = doc.root_element();
    if !root.has_tag_name("gpx") {
        return Err(invalid("Expected a GPX document"));
    }
    let mut track = Vec::new();
    for p in root
        .descendants()
        .filter(|n| n.has_tag_name("trkpt") || n.has_tag_name("rtept"))
    {
        if track.len() == 1000 {
            return Err(invalid("GPX exceeds 1000 points"));
        }
        let read = |s: Option<&str>| {
            s.ok_or_else(|| invalid("Missing GPX coordinate"))?
                .trim()
                .parse::<f64>()
                .map_err(failed)
        };
        track.push(
            Point {
                latitude: read(p.attribute("lat"))?,
                longitude: read(p.attribute("lon"))?,
                altitude: p
                    .children()
                    .find(|n| n.has_tag_name("ele"))
                    .map(|n| read(n.text()))
                    .transpose()?,
            }
            .validate()?,
        );
    }
    if track.is_empty() {
        return Err(invalid("No GPX track or route points"));
    }
    Ok(track)
}

#[derive(Debug, Default)]
pub(super) struct Player {
    progress: Arc<Mutex<GpxPlayback>>,
    worker: Option<JoinHandle<()>>,
}
impl Player {
    pub(super) fn status(&self) -> GpxPlayback {
        lock(&self.progress).clone()
    }
    pub(super) fn pause(&self, paused: bool) -> CoreResult<()> {
        let mut progress = lock(&self.progress);
        if !progress.running {
            return Err(invalid("GPX playback has stopped"));
        }
        progress.paused = paused;
        Ok(())
    }
    pub(super) fn stop(&mut self) {
        lock(&self.progress).running = false;
        if let Some(thread) = self.worker.take()
            && thread.join().is_err()
        {
            log::error!("GPX worker panicked")
        }
    }
    pub(super) fn play(
        &mut self,
        path: &Path,
        speed: u8,
        repeat: bool,
        closing: Arc<AtomicBool>,
        mut send: impl FnMut(Point) -> CoreResult<()> + Send + 'static,
    ) -> CoreResult<()> {
        if !matches!(speed, 1 | 2 | 4 | 8) || !path.is_file() {
            return Err(invalid("Invalid GPX file or speed"));
        }
        let mut raw = String::new();
        fs::File::open(path)
            .map_err(failed)?
            .take(4 * 1024 * 1024 + 1)
            .read_to_string(&mut raw)
            .map_err(failed)?;
        if raw.len() > 4 * 1024 * 1024 {
            return Err(invalid("GPX file exceeds 4 MiB"));
        }
        let points = parse(&raw)?;
        self.stop();
        let progress = Arc::new(Mutex::new(GpxPlayback {
            running: true,
            total: points.len(),
            ..Default::default()
        }));
        self.progress = progress.clone();
        let result = thread::Builder::new()
            .name("emulator-location".into())
            .spawn(move || {
                let delay = Duration::from_millis(1000 / u64::from(speed));
                let mut index = 0;
                let mut remaining = Duration::ZERO;
                let mut last = Instant::now();
                while !closing.load(Ordering::Acquire) {
                    let elapsed = last.elapsed();
                    last = Instant::now();
                    let status = lock(&progress).clone();
                    if !status.running {
                        break;
                    }
                    if !status.paused {
                        remaining = remaining.saturating_sub(elapsed);
                        if remaining.is_zero() {
                            if let Err(e) = send(points[index]) {
                                lock(&progress).error = Some(e.to_string());
                                break;
                            }
                            index += 1;
                            lock(&progress).current = index;
                            if index == points.len() {
                                if !repeat {
                                    break;
                                }
                                index = 0;
                            }
                            remaining = delay;
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                lock(&progress).running = false;
            });
        self.worker = Some(result.map_err(|e| {
            lock(&self.progress).running = false;
            failed(e)
        })?);
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordered_track_and_route_points_have_finite_bounded_coordinates() {
        let points = parse(
            r#"<gpx xmlns="http://www.topografix.com/GPX/1/1">
                <trk><trkseg><trkpt lat="-90" lon="180"><ele>3.2</ele></trkpt></trkseg></trk>
                <rte><rtept lat="1" lon="2"/></rte>
            </gpx>"#,
        )
        .unwrap();
        assert_eq!(points.len(), 2);
        assert_eq!(points[0].altitude, Some(3.2));
        assert_eq!(points[1].longitude, 2.);
        for lat in ["91", "-91", "NaN", "inf", ""] {
            assert!(parse(&format!("<gpx><trkpt lat='{lat}' lon='2'/></gpx>")).is_err());
        }
        assert!(parse("<gpx/>").is_err());
        let document = |n| format!("<gpx>{}</gpx>", "<trkpt lat='0' lon='0'/>".repeat(n));
        assert_eq!(parse(&document(1000)).unwrap().len(), 1000);
        assert!(parse(&document(1001)).is_err());
    }
    #[test]
    fn paused_replay_resumes_repeats_and_stops_with_the_job() {
        use std::sync::mpsc::{RecvTimeoutError, channel};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("route.gpx");
        fs::write(
            &path,
            "<gpx><rtept lat='4' lon='7'/><rtept lat='6' lon='3'/></gpx>",
        )
        .unwrap();
        let (points, rx) = channel();
        let (release, blocked) = channel();
        let closing = Arc::new(AtomicBool::new(false));
        let mut player = Player::default();
        let mut first = true;
        player
            .play(&path, 8, true, closing.clone(), move |p| {
                points.send(p.latitude).unwrap();
                if first {
                    first = false;
                    blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                Ok(())
            })
            .unwrap();
        let read = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(read(), 4.);
        player.pause(true).unwrap();
        release.send(()).unwrap();
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(220)),
            Err(RecvTimeoutError::Timeout)
        );
        player.pause(false).unwrap();
        assert_eq!(read(), 6.);
        assert_eq!(read(), 4.);
        closing.store(true, Ordering::Release);
        player.worker.take().unwrap().join().unwrap();
        assert!(!player.status().running);
        assert!(player.pause(true).is_err());
    }
    #[test]
    fn replay_stops_on_the_first_provider_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.gpx");
        fs::write(&path, "<gpx><rtept lat='4' lon='7'/></gpx>").unwrap();
        let mut player = Player::default();
        player
            .play(&path, 8, true, Arc::default(), |_| Err(failed("no device")))
            .unwrap();
        player.worker.take().unwrap().join().unwrap();
        assert!(!player.status().running);
        assert!(player.status().error.unwrap().contains("no device"));
    }
}

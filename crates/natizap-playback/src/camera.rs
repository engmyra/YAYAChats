//! A call's camera: captured through FFmpeg's own device inputs (V4L2 on
//! Linux, `AVFoundation` on macOS, `DirectShow` on Windows), and handed to
//! the call's pipeline, which mirrors it for the user.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ffmpeg::media::Type;
use ffmpeg::util::frame;
use ffmpeg::{Dictionary, codec};
use ffmpeg_next as ffmpeg;

use crate::devices::{camera_to_open, forget_windows_cameras};
use crate::feed::VideoFeed;
use crate::h264::FRAME_RATE;
use crate::inset::Inset;
use crate::pipeline::{Pipeline, Role, Running, pipeline};
use crate::remote_video::VideoError;

/// The camera, open for a call until dropped.
#[derive(Debug)]
pub struct Camera {
    running: Running,
    inset: Inset,
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.inset.clear();
    }
}

impl Camera {
    /// Opens `device`, or the default camera. The receiver gives the call
    /// one Annex-B access unit per picture, fifteen a second, except while
    /// `inset` lends the pictures to the shared screen. Blocks while the
    /// camera opens; run it off the UI thread.
    ///
    /// # Errors
    ///
    /// Fails when there is no camera or it will not open.
    pub fn start(
        device: Option<&str>,
        inset: Inset,
    ) -> Result<(Self, async_channel::Receiver<Vec<u8>>), VideoError> {
        Self::open(input(device)?, inset)
    }

    /// Opens the device `input` names: an FFmpeg input format and what
    /// it opens.
    fn open(
        input: (&'static str, String),
        inset: Inset,
    ) -> Result<(Self, async_channel::Receiver<Vec<u8>>), VideoError> {
        let (seed, ends) = pipeline(Role::Camera, inset.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let (opened_tx, opened) = std::sync::mpsc::channel();
        // A plain thread: reading the camera blocks.
        std::thread::Builder::new()
            .name("natizap-camera".into())
            .spawn(move || match Capture::open(input) {
                Ok(capture) => {
                    let _ = opened_tx.send(Ok(()));
                    capture.run(seed.build(), &stopping);
                }
                Err(error) => {
                    let _ = opened_tx.send(Err(error));
                }
            })
            .map_err(|error| VideoError::Thread(error.to_string()))?;
        opened
            .recv()
            .map_err(|error| VideoError::Thread(error.to_string()))??;
        let (running, units) = ends.running(move || stop.store(true, Ordering::Relaxed));
        Ok((Self { running, inset }, units))
    }

    /// The user's own picture, to show them.
    #[must_use]
    pub fn preview(&self) -> VideoFeed {
        self.running.preview()
    }

    /// Makes the next picture sent a keyframe: the other end lost some and
    /// cannot go on without one.
    pub fn request_keyframe(&self) {
        self.running.request_keyframe();
    }
}

/// What opens `device`, or the default camera: the platform's camera
/// input in FFmpeg and the device's name there.
pub(crate) fn input(device: Option<&str>) -> Result<(&'static str, String), VideoError> {
    let path = camera_to_open(device).map_err(VideoError::Camera)?;
    Ok((input_format(), path))
}

/// The platform's camera input in FFmpeg.
fn input_format() -> &'static str {
    if cfg!(target_os = "macos") {
        "avfoundation"
    } else if cfg!(target_os = "windows") {
        "dshow"
    } else {
        "v4l2"
    }
}

/// Which way of opening each camera worked last, by input format
/// and device: kept for the run, so toggling the camera in a call
/// does not repeat refused opens.
static OPENED_BY: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);

fn remembered_attempt(format: &str, path: &str) -> Option<usize> {
    OPENED_BY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|opened| opened.get(&format!("{format}\u{1}{path}")).copied())
}

fn remember_attempt(format: &str, path: &str, attempt: usize) {
    OPENED_BY
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new)
        .insert(format!("{format}\u{1}{path}"), attempt);
}

/// The attempts to try, `remembered` first and the rest in their
/// usual loosening order.
fn attempt_order(remembered: Option<usize>, attempts: usize) -> Vec<usize> {
    let mut order: Vec<usize> = remembered
        .filter(|attempt| *attempt < attempts)
        .into_iter()
        .collect();
    order.extend((0..attempts).filter(|attempt| Some(*attempt) != remembered));
    order
}

/// The open camera and the decoder of its pictures.
pub(crate) struct Capture {
    input: ffmpeg::format::context::Input,
    stream: usize,
    decoder: ffmpeg::decoder::Video,
}

impl Capture {
    /// Opens the device `input` names, asking for 640 by 480 pictures at
    /// [`FRAME_RATE`]. Blocks while the camera opens.
    pub(crate) fn open((name, path): (&str, String)) -> Result<Self, VideoError> {
        let failed = |error: ffmpeg::Error| VideoError::Camera(error.to_string());
        ffmpeg::init().map_err(failed)?;
        ffmpeg::device::register_all();
        let format = ffmpeg::device::input::video()
            // FFmpeg names some inputs by every alias, comma-separated:
            // V4L2's is "video4linux2,v4l2".
            .find(|format| format.name().split(',').any(|alias| alias == name))
            .ok_or_else(|| VideoError::Camera(format!("this build has no {name} input")))?;
        // Ask for the call's size and pace first, then loosen:
        // many Windows cameras offer no 640x480 at 15 a second and
        // DirectShow refuses the open outright. The pipeline scales
        // whatever size arrives, so a looser open loses nothing.
        let rate = FRAME_RATE.to_string();
        let attempts: [(&str, &[(&str, &str)]); 4] = [
            (
                "640x480 at the call's pace",
                &[("framerate", &rate), ("video_size", "640x480")],
            ),
            ("640x480", &[("video_size", "640x480")]),
            ("the camera's own size", &[("framerate", "30")]),
            ("the camera's own settings", &[]),
        ];
        // The way that opened this camera last time goes first: a
        // refused DirectShow open can itself take a second, and
        // paying it on every toggle is most of the wait once the
        // probing below is gone.
        let remembered = remembered_attempt(name, &path);
        let mut refusals: Vec<String> = Vec::new();
        let mut opened = None;
        for index in attempt_order(remembered, attempts.len()) {
            let (asked, pairs) = attempts[index];
            let mut options = Dictionary::new();
            // A camera declares its picture in its header; there is
            // nothing to probe. Left alone, FFmpeg's stream probing
            // analyses up to five seconds of pictures before the
            // open returns, which is exactly the five seconds the
            // user waited to see themselves.
            options.set("analyzeduration", "0");
            options.set("probesize", "32768");
            for (key, value) in pairs {
                options.set(key, value);
            }
            match ffmpeg::format::open_with(&path, &format, options) {
                Ok(context) => {
                    remember_attempt(name, &path, index);
                    opened = Some(context.input());
                    break;
                }
                Err(error) => refusals.push(format!("{asked}: {error}")),
            }
        }
        let Some(input) = opened else {
            // The camera may have gone or changed since it was
            // listed; the next open lists Windows' cameras afresh
            // instead of trusting the cached listing again.
            forget_windows_cameras();
            return Err(VideoError::Camera(format!(
                "the camera refused every way of opening it ({})",
                refusals.join("; ")
            )));
        };
        let stream = input
            .streams()
            .best(Type::Video)
            .ok_or_else(|| VideoError::Camera("the camera gives no pictures".into()))?;
        let index = stream.index();
        let decoder = codec::context::Context::from_parameters(stream.parameters())
            .and_then(|context| context.decoder().video())
            .map_err(failed)?;
        Ok(Self {
            input,
            stream: index,
            decoder,
        })
    }

    fn run(self, mut pipeline: Pipeline, stop: &AtomicBool) {
        self.each(stop, |decoded| {
            if pipeline.closed() {
                return false;
            }
            if pipeline.due() {
                pipeline.take(decoded);
            }
            true
        });
    }

    /// Hands every picture the camera gives to `take`, until `stop` is set
    /// or `take` answers `false`. Blocks while the camera runs.
    pub(crate) fn each(mut self, stop: &AtomicBool, mut take: impl FnMut(&frame::Video) -> bool) {
        let mut decoded = frame::Video::empty();
        let stream = self.stream;
        for (from, packet) in self.input.packets() {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if from.index() != stream || self.decoder.send_packet(&packet).is_err() {
                continue;
            }
            while self.decoder.receive_frame(&mut decoded).is_ok() {
                if !take(&decoded) {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Camera, attempt_order};
    use crate::inset::Inset;

    #[test]
    fn the_way_that_opened_the_camera_last_goes_first() {
        assert_eq!(attempt_order(None, 4), [0, 1, 2, 3]);
        assert_eq!(attempt_order(Some(2), 4), [2, 0, 1, 3]);
        assert_eq!(attempt_order(Some(9), 4), [0, 1, 2, 3]);
    }

    #[test]
    fn a_camera_sends_keyframe_first_and_shows_the_user_themselves() {
        // FFmpeg's own test picture, where a test machine has no camera.
        let (camera, units) = match Camera::open(
            ("lavfi", "testsrc=size=640x480:rate=15".to_owned()),
            Inset::default(),
        ) {
            Ok(opened) => opened,
            Err(error) => panic!("{error}"),
        };
        let first = units.recv_blocking().unwrap_or_default();
        // An IDR's NAL type, 5, after SPS (7) and PPS (8).
        let types: Vec<u8> = first
            .windows(5)
            .filter(|window| window[..4] == [0, 0, 0, 1])
            .map(|window| window[4] & 0x1f)
            .collect();
        assert!(types.contains(&7) && types.contains(&5), "{types:?}");
        std::thread::sleep(Duration::from_millis(50));
        let shown = camera.preview().take();
        assert_eq!(
            shown.map(|picture| (picture.width, picture.height)),
            Some((640, 480))
        );
    }
}

//! Writing a video call recording: the pictures as the call showed
//! them — the other end large, the user's own (or the shared screen)
//! in the corner — encoded as H.264 with both sides' mixed sound as
//! AAC beside them, in one MP4, as the call goes. The canvas is a
//! fixed 1280x720 whatever either end sends, so a camera turning or
//! changing size mid-call never breaks the file, and the MP4 is
//! fragmented, so what was recorded still plays if natizap dies
//! mid-call, as a WAV recording's kept-true header does for sound.

use std::path::Path;

use ffmpeg::format::Pixel;
use ffmpeg::software::scaling;
use ffmpeg::util::frame;
use ffmpeg::{ChannelLayout, Rational, codec, format};
use ffmpeg_next as ffmpeg;

use crate::Picture;
use crate::h264::{FRAME_RATE, H264Encoder, Source};
use crate::pipeline::packed;

/// The recording's picture size, fixed for the whole file.
pub const CALL_RECORD_WIDTH: u32 = 1280;
/// The recording's picture height.
pub const CALL_RECORD_HEIGHT: u32 = 720;
/// The corner picture's room, with its margin from the edges.
const INSET_WIDTH: u32 = 320;
const INSET_HEIGHT: u32 = 180;
const INSET_MARGIN: u32 = 16;
/// Pictures between keyframes: a fragment (and a seek point) every
/// two seconds.
const KEYFRAME_EVERY: u64 = 2 * FRAME_RATE as u64;

/// Why a video call recording could not be written.
#[derive(Debug, thiserror::Error)]
pub enum CallRecordError {
    /// FFmpeg could not convert the pictures, encode the sound or
    /// write the file.
    #[error("{0}")]
    Media(#[from] ffmpeg::Error),
    /// The pictures could not be encoded.
    #[error("could not encode the video: {0}")]
    Encode(#[from] openh264::Error),
}

/// A video call recording being written, picture by picture and
/// sound as it mixes. Not `Send` work for the UI thread: it encodes,
/// so it lives on the recording's own thread.
pub struct CallVideoWriter {
    output: format::context::Output,
    encoder: H264Encoder,
    scaler: scaling::Context,
    canvas: Vec<u8>,
    sound: ffmpeg::encoder::Audio,
    sound_rate: u32,
    /// Mixed samples not yet a whole AAC frame.
    pending: Vec<f32>,
    /// Samples handed to the sound encoder, its clock.
    sound_pts: i64,
    /// Pictures actually written to the file.
    pictures: u64,
}

impl std::fmt::Debug for CallVideoWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallVideoWriter").finish_non_exhaustive()
    }
}

impl CallVideoWriter {
    /// Starts the MP4 at `path`, its sound mono at `sound_rate` (the
    /// call's rate). The folder must already exist.
    ///
    /// # Errors
    ///
    /// Fails when FFmpeg cannot make the file or its encoders;
    /// nothing usable is recorded then.
    pub fn start(path: &Path, sound_rate: u32) -> Result<Self, CallRecordError> {
        ffmpeg::init()?;
        // The fragmented MP4 writes its moov (and the video track's
        // avcC) in the header, before any picture is encoded, so the
        // parameter sets must be known by then: without them strict
        // players (Windows' own) play the sound and show no video.
        // Prime the encoder with a black keyframe and take its
        // SPS/PPS for the header; the picture itself is not written.
        let mut encoder = H264Encoder::new(Source::Screen)?;
        let mut black = frame::Video::new(Pixel::YUV420P, CALL_RECORD_WIDTH, CALL_RECORD_HEIGHT);
        black.data_mut(0).fill(16);
        black.data_mut(1).fill(128);
        black.data_mut(2).fill(128);
        let primed = encoder.encode(&black, true)?;
        let avcc = avcc(&primed).ok_or(ffmpeg::Error::InvalidData)?;
        let mut output = format::output_as(&path, "mp4")?;
        let rate = Rational::new(1, i32::try_from(FRAME_RATE).unwrap_or(15));
        let mut context = codec::Context::new_with_codec(
            ffmpeg::decoder::find(codec::Id::H264).ok_or(ffmpeg::Error::DecoderNotFound)?,
        )
        .encoder()
        .video()?;
        context.set_width(CALL_RECORD_WIDTH);
        context.set_height(CALL_RECORD_HEIGHT);
        context.set_format(Pixel::YUV420P);
        context.set_time_base(rate);
        context.set_extradata(Some(avcc));
        {
            let mut stream = output.add_stream(None::<ffmpeg::Codec>)?;
            stream.set_parameters(&context);
            stream.set_time_base(rate);
            stream.set_avg_frame_rate(Rational::new(i32::try_from(FRAME_RATE).unwrap_or(15), 1));
        }
        let sound = sound_encoder(&mut output, sound_rate)?;
        let mut options = ffmpeg::Dictionary::new();
        // Fragmented: each keyframe's fragment is playable as it
        // lands, so a crash mid-call keeps everything up to it
        // instead of leaving an MP4 with no index at all.
        options.set("movflags", "frag_keyframe+empty_moov+default_base_moof");
        options.set("frag_duration", "2000000");
        output.write_header_with(options)?;
        let scaler = scaling::Context::get(
            Pixel::BGRA,
            CALL_RECORD_WIDTH,
            CALL_RECORD_HEIGHT,
            Pixel::YUV420P,
            CALL_RECORD_WIDTH,
            CALL_RECORD_HEIGHT,
            scaling::Flags::BILINEAR,
        )?;
        Ok(Self {
            output,
            encoder,
            scaler,
            canvas: vec![0; (CALL_RECORD_WIDTH * CALL_RECORD_HEIGHT * 4) as usize],
            sound,
            sound_rate,
            pending: Vec::new(),
            sound_pts: 0,
            pictures: 0,
        })
    }

    /// Writes one picture of the recording, the `index`-th at the
    /// call's cadence: `main` large (the other end, or the user's
    /// own when the other end shows none) and `inset` in the corner.
    /// Either may be missing; both missing writes a black picture,
    /// so the file's clock never gaps.
    ///
    /// # Errors
    ///
    /// Fails when the picture cannot be encoded or written.
    pub fn write_picture(
        &mut self,
        index: u64,
        main: Option<&Picture>,
        inset: Option<&Picture>,
    ) -> Result<(), CallRecordError> {
        compose(&mut self.canvas, main, inset);
        let bgra = packed(
            &self.canvas,
            Pixel::BGRA,
            CALL_RECORD_WIDTH,
            CALL_RECORD_HEIGHT,
            (CALL_RECORD_WIDTH * 4) as usize,
        )
        .ok_or(ffmpeg::Error::Bug)?;
        let mut yuv = frame::Video::empty();
        self.scaler.run(&bgra, &mut yuv)?;
        let unit = self
            .encoder
            .encode(&yuv, index.is_multiple_of(KEYFRAME_EVERY))?;
        if unit.is_empty() {
            tracing::warn!(index, "the recording's encoder gave no picture");
            return Ok(());
        }
        let at = i64::try_from(index).unwrap_or(i64::MAX);
        let mut packet = ffmpeg::Packet::copy(&unit);
        packet.set_stream(0);
        packet.set_pts(Some(at));
        packet.set_dts(Some(at));
        packet.set_duration(1);
        if index.is_multiple_of(KEYFRAME_EVERY) {
            packet.set_flags(codec::packet::Flags::KEY);
        }
        let stored = self
            .output
            .stream(0)
            .map_or(Rational::new(1, 15), |stream| stream.time_base());
        packet.rescale_ts(
            Rational::new(1, i32::try_from(FRAME_RATE).unwrap_or(15)),
            stored,
        );
        packet.write_interleaved(&mut self.output)?;
        self.pictures += 1;
        Ok(())
    }

    /// Writes mixed mono `samples` at the rate the writer started
    /// with, as AAC beside the pictures.
    ///
    /// # Errors
    ///
    /// Fails when the sound cannot be encoded or written.
    pub fn write_sound(&mut self, samples: &[i16]) -> Result<(), CallRecordError> {
        self.pending
            .extend(samples.iter().map(|sample| f32::from(*sample) / 32_768.0));
        let frame_size = self.frame_size();
        while self.pending.len() >= frame_size {
            let chunk: Vec<f32> = self.pending.drain(..frame_size).collect();
            self.encode_sound(&chunk)?;
        }
        Ok(())
    }

    /// Finishes the file: the sound left over, padded, and the
    /// trailer.
    ///
    /// # Errors
    ///
    /// Fails when FFmpeg cannot finish the file.
    pub fn finish(mut self) -> Result<(), CallRecordError> {
        if !self.pending.is_empty() {
            let mut chunk = std::mem::take(&mut self.pending);
            chunk.resize(self.frame_size(), 0.0);
            self.encode_sound(&chunk)?;
        }
        self.sound.send_eof()?;
        self.drain_sound()?;
        self.output.write_trailer()?;
        if self.pictures == 0 {
            tracing::warn!("the video recording finished with no pictures written");
        } else {
            tracing::info!(pictures = self.pictures, "video recording written");
        }
        Ok(())
    }

    fn frame_size(&self) -> usize {
        usize::try_from(self.sound.frame_size())
            .unwrap_or(1024)
            .max(1)
    }

    fn encode_sound(&mut self, chunk: &[f32]) -> Result<(), CallRecordError> {
        let mut audio = frame::Audio::new(
            format::Sample::F32(format::sample::Type::Planar),
            chunk.len(),
            ChannelLayout::MONO,
        );
        audio.set_rate(self.sound_rate);
        audio.set_pts(Some(self.sound_pts));
        audio.plane_mut::<f32>(0).copy_from_slice(chunk);
        self.sound_pts += i64::try_from(chunk.len()).unwrap_or(i64::MAX);
        self.sound.send_frame(&audio)?;
        self.drain_sound()
    }

    fn drain_sound(&mut self) -> Result<(), CallRecordError> {
        let stored = self
            .output
            .stream(1)
            .map_or(self.sound.time_base(), |stream| stream.time_base());
        let mut packet = ffmpeg::Packet::empty();
        while self.sound.receive_packet(&mut packet).is_ok() {
            packet.set_stream(1);
            packet.rescale_ts(self.sound.time_base(), stored);
            packet.write_interleaved(&mut self.output)?;
        }
        Ok(())
    }
}

/// The avcC record for the SPS and PPS in an Annex-B access unit,
/// as the MP4 header must carry them before the first picture.
fn avcc(unit: &[u8]) -> Option<Vec<u8>> {
    let (mut sps, mut pps) = (None, None);
    for nal in nals(unit) {
        match nal.first().map(|head| head & 0x1f) {
            Some(7) if nal.len() >= 4 => sps = Some(nal),
            Some(8) => pps = Some(nal),
            _ => {}
        }
    }
    let (sps, pps) = (sps?, pps?);
    let mut record = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    record.extend_from_slice(&u16::try_from(sps.len()).ok()?.to_be_bytes());
    record.extend_from_slice(sps);
    record.push(1);
    record.extend_from_slice(&u16::try_from(pps.len()).ok()?.to_be_bytes());
    record.extend_from_slice(pps);
    Some(record)
}

/// The NAL units in an Annex-B access unit, start codes stripped.
fn nals(unit: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 <= unit.len() {
        if unit[at..at + 3] == [0, 0, 1] {
            starts.push((at, at + 3));
            at += 3;
        } else if at + 4 <= unit.len() && unit[at..at + 4] == [0, 0, 0, 1] {
            starts.push((at, at + 4));
            at += 4;
        } else {
            at += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .filter_map(|(index, &(_, from))| {
            let to = starts.get(index + 1).map_or(unit.len(), |&(next, _)| next);
            let nal = &unit[from..to];
            // Trailing zero bytes belong to the next start code's
            // leading zeros, not to this unit.
            let end = nal
                .iter()
                .rposition(|byte| *byte != 0)
                .map_or(0, |last| last + 1);
            (end > 0).then_some(&nal[..end])
        })
        .collect()
}

/// An AAC encoder for mono sound at `rate`, its stream added to
/// `output` as the second.
fn sound_encoder(
    output: &mut format::context::Output,
    rate: u32,
) -> Result<ffmpeg::encoder::Audio, ffmpeg::Error> {
    let codec = ffmpeg::encoder::find(codec::Id::AAC).ok_or(ffmpeg::Error::EncoderNotFound)?;
    let global = output
        .format()
        .flags()
        .contains(format::flag::Flags::GLOBAL_HEADER);
    let rate_i32 = i32::try_from(rate).map_err(|_| ffmpeg::Error::InvalidData)?;
    let mut stream = output.add_stream(codec)?;
    let mut encoder = codec::context::Context::new_with_codec(codec)
        .encoder()
        .audio()?;
    encoder.set_rate(rate_i32);
    encoder.set_channel_layout(ChannelLayout::MONO);
    encoder.set_format(format::Sample::F32(format::sample::Type::Planar));
    encoder.set_bit_rate(64_000);
    encoder.set_time_base((1, rate_i32));
    if global {
        encoder.set_flags(codec::Flags::GLOBAL_HEADER);
    }
    let encoder = encoder.open_as(codec)?;
    stream.set_parameters(&encoder);
    stream.set_time_base((1, rate_i32));
    Ok(encoder)
}

/// `canvas` (BGRA, the recording's size) as one picture of the
/// recording: black, `main` fitted whole into it, and `inset`
/// fitted into its corner room over a pale rim. With no `main`, the
/// inset takes the whole canvas, as the call's stage does.
fn compose(canvas: &mut [u8], main: Option<&Picture>, inset: Option<&Picture>) {
    // Opaque black (BGRA).
    for pixel in canvas.as_chunks_mut::<4>().0 {
        *pixel = [0, 0, 0, 255];
    }
    match (main, inset) {
        (Some(main), inset) => {
            draw(canvas, main, (0, 0, CALL_RECORD_WIDTH, CALL_RECORD_HEIGHT));
            if let Some(inset) = inset {
                let x = CALL_RECORD_WIDTH - INSET_MARGIN - INSET_WIDTH;
                let y = CALL_RECORD_HEIGHT - INSET_MARGIN - INSET_HEIGHT;
                // A pale rim, so the corner picture reads against a
                // dark main one.
                fill(
                    canvas,
                    (x - 2, y - 2, INSET_WIDTH + 4, INSET_HEIGHT + 4),
                    220,
                );
                draw(canvas, inset, (x, y, INSET_WIDTH, INSET_HEIGHT));
            }
        }
        (None, Some(inset)) => {
            draw(canvas, inset, (0, 0, CALL_RECORD_WIDTH, CALL_RECORD_HEIGHT));
        }
        (None, None) => {}
    }
}

/// Fills `rect` (x, y, width, height) of `canvas` with grey `shade`.
fn fill(canvas: &mut [u8], (x, y, width, height): (u32, u32, u32, u32), shade: u8) {
    for row in y..(y + height).min(CALL_RECORD_HEIGHT) {
        for column in x..(x + width).min(CALL_RECORD_WIDTH) {
            let at = ((row * CALL_RECORD_WIDTH + column) * 4) as usize;
            if let Some(pixel) = canvas.get_mut(at..at + 4) {
                pixel.copy_from_slice(&[shade, shade, shade, 255]);
            }
        }
    }
}

/// Draws `picture` fitted whole (never cropped, never stretched)
/// into `rect` of `canvas`, nearest neighbour: at the call's
/// cadence on the recording's thread, and the sources are already
/// scaled by their pipelines.
fn draw(canvas: &mut [u8], picture: &Picture, (x, y, width, height): (u32, u32, u32, u32)) {
    if picture.width == 0
        || picture.height == 0
        || picture.bgra.len() < (picture.width * picture.height * 4) as usize
    {
        return;
    }
    let (drawn_width, drawn_height) = if u64::from(width) * u64::from(picture.height)
        <= u64::from(height) * u64::from(picture.width)
    {
        (
            width,
            (u64::from(width) * u64::from(picture.height) / u64::from(picture.width)).max(1) as u32,
        )
    } else {
        (
            (u64::from(height) * u64::from(picture.width) / u64::from(picture.height)).max(1)
                as u32,
            height,
        )
    };
    let left = x + (width - drawn_width) / 2;
    let top = y + (height - drawn_height) / 2;
    for row in 0..drawn_height {
        let from_row = row * picture.height / drawn_height;
        for column in 0..drawn_width {
            let from_column = column * picture.width / drawn_width;
            let from = ((from_row * picture.width + from_column) * 4) as usize;
            let at = (((top + row) * CALL_RECORD_WIDTH + left + column) * 4) as usize;
            if let (Some(source), Some(target)) =
                (picture.bgra.get(from..from + 4), canvas.get_mut(at..at + 4))
            {
                target.copy_from_slice(source);
                target[3] = 255;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{CALL_RECORD_HEIGHT, CALL_RECORD_WIDTH, CallVideoWriter, avcc, compose};
    use crate::Picture;

    fn picture(width: u32, height: u32, shade: u8) -> Picture {
        let mut bgra = vec![0; (width * height * 4) as usize];
        for pixel in bgra.as_chunks_mut::<4>().0 {
            *pixel = [shade, shade, shade, 255];
        }
        Picture {
            width,
            height,
            bgra,
        }
    }

    fn at(canvas: &[u8], x: u32, y: u32) -> u8 {
        canvas[((y * CALL_RECORD_WIDTH + x) * 4) as usize]
    }

    #[test]
    fn the_main_picture_fills_and_the_inset_sits_in_the_corner() {
        let mut canvas = vec![0; (CALL_RECORD_WIDTH * CALL_RECORD_HEIGHT * 4) as usize];
        compose(
            &mut canvas,
            Some(&picture(640, 480, 40)),
            Some(&picture(320, 240, 200)),
        );
        // The 4:3 main picture is pillarboxed: black at the sides,
        // its shade in the middle.
        assert_eq!(at(&canvas, 4, 360), 0);
        assert_eq!(at(&canvas, 640, 360), 40);
        // The inset is in the bottom-right corner, over the main.
        assert_eq!(
            at(&canvas, CALL_RECORD_WIDTH - 100, CALL_RECORD_HEIGHT - 60),
            200
        );
    }

    #[test]
    fn without_a_main_picture_the_inset_takes_the_canvas() {
        let mut canvas = vec![0; (CALL_RECORD_WIDTH * CALL_RECORD_HEIGHT * 4) as usize];
        compose(&mut canvas, None, Some(&picture(1280, 720, 90)));
        assert_eq!(at(&canvas, 4, 4), 90);
        compose(&mut canvas, None, None);
        assert_eq!(at(&canvas, 640, 360), 0);
    }

    #[test]
    fn the_avcc_record_carries_the_parameter_sets() {
        // SPS (profile 66, level 30) and PPS behind start codes,
        // then an IDR picture that must not leak into the record.
        let unit = [
            0, 0, 0, 1, 0x67, 66, 0, 30, 0xda, 0, 0, 1, 0x68, 0xce, 0x38, 0x80, 0, 0, 0, 1, 0x65,
            0x88,
        ];
        let record = avcc(&unit).unwrap();
        assert_eq!(
            record,
            [
                1, 66, 0, 30, 0xff, 0xe1, 0, 5, 0x67, 66, 0, 30, 0xda, 1, 0, 4, 0x68, 0xce, 0x38,
                0x80,
            ]
        );
        assert_eq!(avcc(&[0, 0, 1, 0x65, 0x88]), None);
    }

    #[test]
    fn a_recording_writes_an_mp4_with_pictures_and_sound() -> Result<(), Box<dyn std::error::Error>>
    {
        let path =
            std::env::temp_dir().join(format!("natizap-call-record-{}.mp4", std::process::id()));
        let mut writer = CallVideoWriter::start(&path, 16_000)?;
        // Two seconds: thirty pictures and 32,000 samples of a tone.
        for index in 0..30_u64 {
            let main = picture(640, 480, u8::try_from(index * 4).unwrap_or(0));
            writer.write_picture(index, Some(&main), Some(&picture(320, 240, 200)))?;
            writer.write_sound(&vec![4_000_i16; 16_000 / 15])?;
        }
        writer.finish()?;
        let probe = crate::probe(&path)?;
        assert_eq!(probe.width, Some(CALL_RECORD_WIDTH));
        assert_eq!(probe.height, Some(CALL_RECORD_HEIGHT));
        let seconds = probe
            .duration
            .map_or(0.0, |duration| duration.as_secs_f64());
        assert!((1.5..2.6).contains(&seconds), "duration {seconds}");
        // The sound is really in it: the file decodes with a picture
        // and is far larger than a silent black two seconds would be
        // is not asserted; the container holding both streams is.
        // The header carries avcC (the fragmented moov is written
        // before the first picture, so without it players show no
        // video), and video packets really landed in the file.
        let bytes = std::fs::read(&path)?;
        assert!(
            bytes.windows(4).any(|window| window == b"avcC"),
            "no avcC in the recording"
        );
        let mut input = ffmpeg_next::format::input(&path)?;
        assert_eq!(input.streams().count(), 2);
        let video_packets = input
            .packets()
            .filter(|(stream, _)| stream.index() == 0)
            .count();
        assert!(video_packets >= 25, "only {video_packets} video packets");
        std::fs::remove_file(&path)?;
        Ok(())
    }
}

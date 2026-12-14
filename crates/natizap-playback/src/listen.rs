//! A recording's sound as plain samples, for listening machines such as a
//! speech model rather than for the sound card.

use std::path::Path;

use ffmpeg::ChannelLayout;
use ffmpeg::format::Sample;
use ffmpeg::format::sample::Type as SampleType;
use ffmpeg::media::Type;
use ffmpeg::software::resampling;
use ffmpeg::util::frame;
use ffmpeg_next as ffmpeg;

use crate::poster::MediaFileError;

/// The sound of the file at `path`, mono, `rate` samples a second, from
/// start to end.
///
/// # Errors
///
/// Fails when FFmpeg cannot open or decode the file, or it has no sound.
pub fn samples(path: &Path, rate: u32) -> Result<Vec<f32>, MediaFileError> {
    let mut input = ffmpeg::format::input(path)?;
    let stream = input
        .streams()
        .best(Type::Audio)
        .ok_or(MediaFileError::NoAudio)?;
    let index = stream.index();
    let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())?
        .decoder()
        .audio()?;
    let layout = if decoder.channel_layout().is_empty() {
        ChannelLayout::default(i32::from(decoder.channels()))
    } else {
        decoder.channel_layout()
    };
    let mut resampler = resampling::Context::get(
        decoder.format(),
        layout,
        decoder.rate(),
        Sample::F32(SampleType::Packed),
        ChannelLayout::MONO,
        rate,
    )?;
    let mut out = Vec::new();
    let mut take = |decoder: &mut ffmpeg::decoder::Audio,
                    resampler: &mut resampling::Context|
     -> Result<(), MediaFileError> {
        let mut heard = frame::Audio::empty();
        while decoder.receive_frame(&mut heard).is_ok() {
            if heard.channel_layout().is_empty() {
                heard.set_channel_layout(layout);
            }
            let mut mono = frame::Audio::empty();
            resampler.run(&heard, &mut mono)?;
            // The plane can hold fewer samples than the frame
            // claims on a damaged file; slicing to the claim
            // panicked and took the app down with the note.
            let plane = mono.plane::<f32>(0);
            out.extend_from_slice(&plane[..mono.samples().min(plane.len())]);
        }
        Ok(())
    };
    for (stream, packet) in input.packets() {
        if stream.index() == index {
            decoder.send_packet(&packet)?;
            take(&mut decoder, &mut resampler)?;
        }
    }
    decoder.send_eof()?;
    take(&mut decoder, &mut resampler)?;
    Ok(out)
}

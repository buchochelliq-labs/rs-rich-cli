//! Sound in recordings: `Set Audio on` in a tape, or `rich record --audio`.
//!
//! The recorder makes a directory and names it in the recorded program's
//! environment as [`ENV`] (`RICH_RECORD_AUDIO`). A program that plays
//! sound writes what it plays there too, as well as playing it on its
//! sound card. intuiTUIve's audio outputs do it by themselves: they play
//! on the device as usual and copy every block the device plays into the
//! stream, timed by the device's callbacks (its latency counted, an
//! underrun kept as silence), so the sound stays in step with the frames.
//! With no device to open (CI, a headless machine) they play to the
//! stream alone, on the real clock. Each stream is a file of its own,
//! ending `.pcm`: a 24-byte header, then the samples as they play,
//! interleaved little-endian `f32`.
//!
//! | bytes | what |
//! |-------|------|
//! | 0..8  | the magic `RRAUDIO1` |
//! | 8..12 | samples a second (`u32` LE), within [`SAMPLE_RATES`] |
//! | 12..14 | channels (`u16` LE), 1 to [`MAX_CHANNELS`] |
//! | 14..16 | reserved: zero |
//! | 16..24 | when the first sample played, nanoseconds since the Unix epoch (`u64` LE) |
//!
//! The format is written down, with golden files, in [`docs/formats/rraudio.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/rraudio/).
//! The recorder reads version 1 (the magic's last byte): a stream of another
//! version, or one whose header is out of range, is skipped with a
//! warning, and so is a file that would take the sound past
//! [`MAX_SOUND_BYTES`]. Only regular files are read.
//!
//! Sample `n` plays `n / rate` seconds after the time in the header: a
//! program writes its samples as they play, or all at once. When the tape
//! ends, the recorder puts every stream on the recording's clock
//! ([`compose`]): what played while the recording was hidden (`Hide`) is
//! cut, as the frames are, and the streams are mixed into one [`Audio`]
//! track. An MP4 carries it as AAC; the other outputs get a WAV beside
//! them ([`Audio::wav`]).

use std::fmt;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::tapes::Warning;

/// The environment variable the recorded program finds the directory in.
pub const ENV: &str = "RICH_RECORD_AUDIO";

/// The magic a stream starts with.
pub const MAGIC: &[u8; 8] = b"RRAUDIO1";

/// The size of a stream's header, in bytes.
pub const HEADER: usize = 24;

/// The sample rates a stream may have, in samples a second.
pub const SAMPLE_RATES: std::ops::RangeInclusive<u32> = 8_000..=384_000;

/// The most channels a stream may have.
pub const MAX_CHANNELS: u16 = 8;

/// The most bytes of streams read for one recording (512 MiB): a stream
/// that would pass it is skipped.
pub const MAX_SOUND_BYTES: u64 = 512 << 20;

/// The most samples a recording's sound track holds, counted from the
/// video's start, every channel's included (2²⁷, about 23 minutes of 48 kHz
/// stereo): a longer track is not kept.
pub const MAX_TRACK_SAMPLES: usize = 1 << 27;

/// Why a sound stream was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StreamProblem {
    /// It does not start with a stream's header.
    NotAStream,
    /// It is a later version of the format than this recorder reads.
    NewerVersion {
        /// Its magic's version byte.
        version: u8,
    },
    /// Its sample rate is outside [`SAMPLE_RATES`].
    BadRate {
        /// The rate it gave.
        rate: u32,
    },
    /// Its channel count is 0 or more than [`MAX_CHANNELS`].
    BadChannels {
        /// The count it gave.
        channels: u16,
    },
    /// Its reserved header bytes are not zero.
    Reserved,
    /// It would take the sound past [`MAX_SOUND_BYTES`].
    TooLarge {
        /// Its size, in bytes.
        bytes: u64,
    },
    /// It could not be read.
    Unreadable {
        /// Why, as the system says.
        message: String,
    },
}

impl fmt::Display for StreamProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StreamProblem::NotAStream => write!(f, "it does not start with {MAGIC:?}"),
            StreamProblem::NewerVersion { version } => write!(
                f,
                "it is version {} of the format; this recorder reads version 1",
                char::from(*version).escape_default()
            ),
            StreamProblem::BadRate { rate } => write!(
                f,
                "its rate, {rate} samples a second, is outside {} to {}",
                SAMPLE_RATES.start(),
                SAMPLE_RATES.end()
            ),
            StreamProblem::BadChannels { channels } => {
                write!(
                    f,
                    "it has {channels} channels; 1 to {MAX_CHANNELS} are read"
                )
            }
            StreamProblem::Reserved => f.write_str("its reserved header bytes are not zero"),
            StreamProblem::TooLarge { bytes } => write!(
                f,
                "its {bytes} bytes would take the sound past {MAX_SOUND_BYTES} bytes"
            ),
            StreamProblem::Unreadable { message } => write!(f, "it could not be read: {message}"),
        }
    }
}

/// One stream a program wrote.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stream {
    /// Samples a second.
    pub rate: u32,
    /// Channels a frame has.
    pub channels: u16,
    /// When its first sample played.
    pub start: SystemTime,
    /// Its samples, interleaved.
    pub samples: Vec<f32>,
}

impl Stream {
    /// A stream's header and samples.
    #[cfg(test)]
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let nanos = self
            .start
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        let mut out = Vec::with_capacity(HEADER + self.samples.len() * 4);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&nanos.to_le_bytes());
        for sample in &self.samples {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    /// Read a stream, its header checked. A stream cut off mid-frame (its
    /// program ended while writing) keeps its whole frames.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Stream, StreamProblem> {
        if bytes.len() < HEADER || bytes[..7] != MAGIC[..7] {
            return Err(StreamProblem::NotAStream);
        }
        if bytes[7] != MAGIC[7] {
            return Err(StreamProblem::NewerVersion { version: bytes[7] });
        }
        let field = |range: std::ops::Range<usize>| &bytes[range];
        let rate = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let channels = u16::from_le_bytes([bytes[12], bytes[13]]);
        let mut nanos = [0; 8];
        nanos.copy_from_slice(field(16..24));
        let nanos = u64::from_le_bytes(nanos);
        if !SAMPLE_RATES.contains(&rate) {
            return Err(StreamProblem::BadRate { rate });
        }
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(StreamProblem::BadChannels { channels });
        }
        if field(14..16) != [0, 0] {
            return Err(StreamProblem::Reserved);
        }
        let frame = usize::from(channels) * 4;
        let body = &bytes[HEADER..];
        let whole = body.len() / frame * frame;
        let samples = body[..whole]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .map(|s| if s.is_finite() { s } else { 0.0 })
            .collect();
        Ok(Stream {
            rate,
            channels,
            start: UNIX_EPOCH + Duration::from_nanos(nanos),
            samples,
        })
    }

    /// Frames it holds.
    fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    /// Channel `channel` (the last one past its channels) at `position`
    /// frames, between frames by straight lines; silence outside.
    fn at(&self, position: f64, channel: usize) -> f32 {
        let channels = usize::from(self.channels);
        let channel = channel.min(channels - 1);
        let frames = self.frames();
        if position < 0.0 || frames == 0 || position > (frames - 1) as f64 {
            return 0.0;
        }
        let i = position.floor() as usize;
        let fraction = (position - i as f64) as f32;
        let a = self.samples[i * channels + channel];
        let b = self
            .samples
            .get((i + 1) * channels + channel)
            .copied()
            .unwrap_or(a);
        a + (b - a) * fraction
    }
}

/// The streams in `dir` (regular files ending `.pcm`), in name order, and
/// a warning for each one skipped: not a stream, out of range, or past
/// [`MAX_SOUND_BYTES`] with those before it.
pub(crate) fn read_dir(dir: &Path) -> (Vec<Stream>, Vec<Warning>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (Vec::new(), Vec::new());
    };
    let mut paths: Vec<_> = entries
        .filter_map(Result::ok)
        // The program wrote these: a link (to a device, say) is not read.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "pcm"))
        .collect();
    paths.sort();
    let (mut streams, mut warnings) = (Vec::new(), Vec::new());
    let mut budget = MAX_SOUND_BYTES;
    for path in paths {
        let file = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut skip = |problem| {
            warnings.push(Warning::SoundSkipped {
                file: file.clone(),
                problem,
            })
        };
        let unreadable = |error: std::io::Error| StreamProblem::Unreadable {
            message: error.to_string(),
        };
        let opened = std::fs::File::open(&path).and_then(|f| Ok((f.metadata()?.len(), f)));
        let (size, handle) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                skip(unreadable(error));
                continue;
            }
        };
        if size > budget {
            skip(StreamProblem::TooLarge { bytes: size });
            continue;
        }
        // Read no more than the size it had, even if it grows meanwhile.
        let mut bytes = Vec::with_capacity(size as usize);
        if let Err(error) = handle.take(size).read_to_end(&mut bytes) {
            skip(unreadable(error));
            continue;
        }
        budget -= bytes.len() as u64;
        match Stream::parse(&bytes) {
            Ok(stream) => streams.push(stream),
            Err(problem) => skip(problem),
        }
    }
    (streams, warnings)
}

/// A stretch of the recording that was shown (from a `Show` to a `Hide`):
/// what the wall clock said at its start, and where it starts and how long
/// it lasts on the recording's timeline, in seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Span {
    /// What the wall clock said when it started.
    pub wall: SystemTime,
    /// Where it starts on the timeline, in seconds.
    pub at: f64,
    /// How long it lasts, in seconds.
    pub length: f64,
}

/// A recording's sound: one track, on the video's clock.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Audio {
    /// Samples a second.
    pub rate: u32,
    /// Channels a frame has.
    pub channels: u16,
    /// Where the track starts on the video's clock, in seconds: what an MP4
    /// gives FFmpeg as `-itsoffset`.
    pub offset: f64,
    /// The track, interleaved, from `offset` on.
    pub samples: Vec<f32>,
}

impl Audio {
    /// How long the track plays, from its offset.
    pub fn duration(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.channels.max(1)) / f64::from(self.rate.max(1))
    }

    /// The track as a 16-bit PCM WAV file. With `from_zero`, silence fills
    /// its [`offset`](Self::offset) first, so it plays in step with a GIF,
    /// an APNG or the page's player started at the same moment.
    pub fn wav(&self, from_zero: bool) -> Vec<u8> {
        let lead = if from_zero {
            (self.offset.max(0.0) * f64::from(self.rate)).round() as usize
                * usize::from(self.channels)
        } else {
            0
        };
        let count = lead + self.samples.len();
        let data = u32::try_from(count * 2).unwrap_or(u32::MAX - 36);
        let block = self.channels * 2;
        let mut out = Vec::with_capacity(44 + count * 2);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&self.channels.to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * u32::from(block)).to_le_bytes());
        out.extend_from_slice(&block.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data.to_le_bytes());
        out.resize(44 + lead * 2, 0);
        for sample in &self.samples {
            let value = (sample.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&value.to_le_bytes());
        }
        out
    }
}

/// Seconds from `earlier` to `later`, negative when `later` is earlier.
fn seconds_between(earlier: SystemTime, later: SystemTime) -> f64 {
    match later.duration_since(earlier) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// Put `streams` on the recording's clock and mix them into one track.
/// `spans` are the shown stretches of the timeline; sound outside them is
/// cut, as the frames are. `zero` is the timeline's time that is the
/// video's start (its first frame). The track runs at the highest rate and
/// in the most channels of the streams (a stream with fewer channels
/// repeats its last one), from the first moment one of them plays.
/// `None` when no stream plays while the recording is shown; an error when
/// the track, counted from the video's start, would hold more than
/// [`MAX_TRACK_SAMPLES`].
pub(crate) fn compose(
    streams: &[Stream],
    spans: &[Span],
    zero: f64,
) -> Result<Option<Audio>, Warning> {
    let (Some(rate), Some(channels)) = (
        streams.iter().map(|s| s.rate).max(),
        streams.iter().map(|s| s.channels).max(),
    ) else {
        return Ok(None);
    };
    let step = 1.0 / f64::from(rate);
    // Where each stream starts and ends on the video's clock, within each
    // span it plays in.
    let mut placed: Vec<(&Stream, &Span, f64, f64)> = Vec::new();
    for stream in streams {
        let length = stream.frames() as f64 / f64::from(stream.rate);
        for span in spans {
            // The stream's time 0 is `lead` seconds into the span.
            let lead = seconds_between(span.wall, stream.start);
            let from = lead.max(0.0);
            let to = (lead + length).min(span.length);
            if to > from {
                placed.push((stream, span, span.at + from - zero, span.at + to - zero));
            }
        }
    }
    let start = placed
        .iter()
        .map(|p| p.2)
        .fold(f64::INFINITY, f64::min)
        .max(0.0);
    let end = placed.iter().map(|p| p.3).fold(f64::NEG_INFINITY, f64::max);
    if placed.is_empty() || end <= start {
        return Ok(None);
    }
    let width = usize::from(channels);
    // The whole track, its lead of silence included (as `wav(true)` writes
    // it), within the cap: checked as a float first, so a stream claiming
    // to start hours away cannot overflow.
    let total = end * f64::from(rate) * width as f64;
    if !total.is_finite() || total > MAX_TRACK_SAMPLES as f64 {
        return Err(Warning::SoundTooLong);
    }
    let frames = ((end - start) * f64::from(rate)).ceil() as usize;
    let Some(length) = frames
        .checked_mul(width)
        .filter(|n| *n <= MAX_TRACK_SAMPLES)
    else {
        return Err(Warning::SoundTooLong);
    };
    let mut samples = vec![0.0f32; length];
    for (stream, span, from, to) in placed {
        let lead = seconds_between(span.wall, stream.start);
        let first = ((from - start) * f64::from(rate)).ceil().max(0.0) as usize;
        let last = (((to - start) * f64::from(rate)).ceil() as usize).min(frames);
        for j in first..last {
            let video = start + j as f64 * step;
            // Back to the stream's own time.
            let own = video + zero - span.at - lead;
            let position = own * f64::from(stream.rate);
            for c in 0..width {
                samples[j * width + c] += stream.at(position, c);
            }
        }
    }
    samples.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    Ok(Some(Audio {
        rate,
        channels,
        offset: start,
        samples,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: f64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_700_000_000) + Duration::from_secs_f64(seconds)
    }

    fn ramp(start: f64, rate: u32, frames: usize) -> Stream {
        Stream {
            rate,
            channels: 1,
            start: at(start),
            samples: (0..frames).map(|i| i as f32 / 10_000.0).collect(),
        }
    }

    #[test]
    fn a_stream_round_trips_and_a_cut_frame_is_dropped() {
        let stream = Stream {
            rate: 8000,
            channels: 2,
            start: at(1.5),
            samples: vec![0.25, -0.5, 1.0, 0.0],
        };
        let mut bytes = stream.to_bytes();
        assert_eq!(Stream::parse(&bytes), Ok(stream.clone()));
        bytes.extend_from_slice(&0.5f32.to_le_bytes());
        assert_eq!(Stream::parse(&bytes).unwrap().samples.len(), 4);
        assert_eq!(Stream::parse(b"RRAUDIO0"), Err(StreamProblem::NotAStream));
        assert_eq!(Stream::parse(&bytes[..20]), Err(StreamProblem::NotAStream));
    }

    #[test]
    fn a_stream_lands_where_it_played_on_the_shown_timeline() {
        // Shown from wall 10 s (timeline 0) on; the video starts at 0.2.
        let spans = [Span {
            wall: at(10.0),
            at: 0.0,
            length: 5.0,
        }];
        let audio = compose(&[ramp(11.0, 1000, 500)], &spans, 0.2)
            .unwrap()
            .unwrap();
        assert!((audio.offset - 0.8).abs() < 1e-9, "{}", audio.offset);
        assert_eq!(audio.samples.len(), 500);
        assert!((audio.samples[100] - 0.01).abs() < 1e-5);
        assert!((audio.duration() - 0.5).abs() < 1e-9);
    }

    #[test]
    fn hidden_sound_is_cut_as_the_frames_are() {
        // Shown 0..1 s (wall 10..11), hidden 2 s, shown again from wall 13
        // at timeline 1.
        let spans = [
            Span {
                wall: at(10.0),
                at: 0.0,
                length: 1.0,
            },
            Span {
                wall: at(13.0),
                at: 1.0,
                length: 4.0,
            },
        ];
        // From wall 10.5 to 13.5: half a second shown, 2 s hidden, half a
        // second shown.
        let audio = compose(&[ramp(10.5, 1000, 3000)], &spans, 0.0)
            .unwrap()
            .unwrap();
        assert!((audio.offset - 0.5).abs() < 1e-9);
        assert_eq!(audio.samples.len(), 1000);
        assert!((audio.samples[499] - 0.0499).abs() < 1e-5);
        // Right after the cut: 2.5 s into the stream.
        assert!((audio.samples[500] - 0.25).abs() < 1e-5);
        // A stream entirely while hidden is no sound at all.
        assert!(
            compose(&[ramp(11.2, 1000, 1000)], &spans, 0.0)
                .unwrap()
                .is_none()
        );
        assert!(compose(&[], &spans, 0.0).unwrap().is_none());
    }

    #[test]
    fn streams_are_mixed_at_the_highest_rate_and_most_channels() {
        let spans = [Span {
            wall: at(0.0),
            at: 0.0,
            length: 10.0,
        }];
        let mono = Stream {
            rate: 1000,
            channels: 1,
            start: at(1.0),
            samples: vec![0.25; 1000],
        };
        let stereo = Stream {
            rate: 2000,
            channels: 2,
            start: at(1.0),
            samples: [0.5, -0.5].repeat(2000),
        };
        let audio = compose(&[mono, stereo], &spans, 0.0).unwrap().unwrap();
        assert_eq!((audio.rate, audio.channels), (2000, 2));
        assert!((audio.samples[200] - 0.75).abs() < 1e-6);
        assert!((audio.samples[201] + 0.25).abs() < 1e-6);
    }

    #[test]
    fn headers_out_of_range_are_refused() {
        let good = Stream {
            rate: 48_000,
            channels: 2,
            start: at(0.0),
            samples: vec![0.0; 4],
        }
        .to_bytes();
        let with = |at: usize, bytes: &[u8]| {
            let mut out = good.clone();
            out[at..at + bytes.len()].copy_from_slice(bytes);
            Stream::parse(&out)
        };
        assert!(Stream::parse(&good).is_ok());
        assert_eq!(
            with(7, b"2"),
            Err(StreamProblem::NewerVersion { version: b'2' })
        );
        assert_eq!(
            with(8, &4_000_000_000u32.to_le_bytes()),
            Err(StreamProblem::BadRate {
                rate: 4_000_000_000
            })
        );
        assert_eq!(
            with(8, &7_999u32.to_le_bytes()),
            Err(StreamProblem::BadRate { rate: 7_999 })
        );
        assert_eq!(
            with(12, &65_535u16.to_le_bytes()),
            Err(StreamProblem::BadChannels { channels: 65_535 })
        );
        assert_eq!(
            with(12, &0u16.to_le_bytes()),
            Err(StreamProblem::BadChannels { channels: 0 })
        );
        assert_eq!(with(14, &[1, 0]), Err(StreamProblem::Reserved));
    }

    #[test]
    fn a_track_past_the_cap_is_refused_not_allocated() {
        let spans = [Span {
            wall: at(0.0),
            at: 0.0,
            length: 3600.0,
        }];
        // Two short streams an hour apart, at the highest rate and the most
        // channels: the track would be 3600 s x 384 kHz x 8.
        let stream = |start: f64| Stream {
            rate: *SAMPLE_RATES.end(),
            channels: MAX_CHANNELS,
            start: at(start),
            samples: vec![0.1; 8 * 16],
        };
        assert_eq!(
            compose(&[stream(0.0), stream(3599.0)], &spans, 0.0),
            Err(Warning::SoundTooLong)
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_regular_files_within_the_budget_are_read() {
        let dir = std::env::temp_dir().join(format!("rich-record-sound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stream = Stream {
            rate: 8_000,
            channels: 1,
            start: at(0.0),
            samples: vec![0.5; 8],
        };
        std::fs::write(dir.join("a.pcm"), stream.to_bytes()).unwrap();
        std::fs::write(dir.join("b.pcm"), b"not a stream").unwrap();
        std::os::unix::fs::symlink("/dev/zero", dir.join("c.pcm")).unwrap();
        let (streams, warnings) = read_dir(&dir);
        assert_eq!(streams, [stream]);
        assert_eq!(
            warnings,
            [Warning::SoundSkipped {
                file: "b.pcm".into(),
                problem: StreamProblem::NotAStream
            }]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The golden streams of [`docs/formats/rraudio.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/rraudio/), read as written
    /// down: these files must read the same in every release of 1.x.
    #[test]
    fn the_golden_streams_read_as_written_down() {
        let golden = |name: &str| {
            std::fs::read(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("tests/formats/rraudio")
                    .join(name),
            )
            .unwrap()
        };
        let start = UNIX_EPOCH + Duration::from_nanos(1_700_000_000_000_000_000);
        assert_eq!(
            Stream::parse(&golden("mono-8000.pcm")),
            Ok(Stream {
                rate: 8000,
                channels: 1,
                start,
                samples: vec![0.0, 0.25, -0.5, 1.0],
            })
        );
        let stereo = Stream::parse(&golden("stereo-48000.pcm")).unwrap();
        assert_eq!((stereo.rate, stereo.channels), (48_000, 2));
        assert_eq!(stereo.start, start + Duration::from_millis(500));
        assert_eq!(stereo.samples, [0.5, -0.5, 0.25, -0.25]);
        // A frame cut off keeps the whole ones.
        assert_eq!(
            Stream::parse(&golden("stereo-cut.pcm")).unwrap().samples,
            [0.5, -0.5]
        );
        for (file, problem) in [
            (
                "version-2.pcm",
                StreamProblem::NewerVersion { version: b'2' },
            ),
            ("reserved-set.pcm", StreamProblem::Reserved),
            (
                "rate-too-high.pcm",
                StreamProblem::BadRate {
                    rate: 4_000_000_000,
                },
            ),
            (
                "channels-too-many.pcm",
                StreamProblem::BadChannels { channels: 65_535 },
            ),
        ] {
            assert_eq!(Stream::parse(&golden(file)), Err(problem), "{file}");
        }
    }

    #[test]
    fn the_wav_is_16_bit_pcm_from_zero_or_from_its_offset() {
        let audio = Audio {
            rate: 1000,
            channels: 1,
            offset: 0.5,
            samples: vec![1.0, -1.0, 0.0],
        };
        let plain = audio.wav(false);
        assert_eq!(&plain[..4], b"RIFF");
        assert_eq!(&plain[8..16], b"WAVEfmt ");
        assert_eq!(plain.len(), 44 + 6);
        assert_eq!(&plain[44..], &[0xff, 0x7f, 0x01, 0x80, 0, 0]);
        let padded = audio.wav(true);
        assert_eq!(padded.len(), 44 + 1000 + 6);
        assert_eq!(u32::from_le_bytes(padded[40..44].try_into().unwrap()), 1006);
        assert!(padded[44..1044].iter().all(|b| *b == 0));
    }
}

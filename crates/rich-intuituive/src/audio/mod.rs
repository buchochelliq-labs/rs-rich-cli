//! Sound in and out: a sound card captured into a signal, raw PCM and WAV
//! files read a buffer at a time, and what is shown recorded to a WAV. A
//! plugin, not core: the module is there only with the off-by-default
//! `pcm` feature, which `audio` and `wav` turn on.
//!
//! Every source gives the same thing, a [`Matrix`]: one row a channel,
//! each sample from -1 to 1. What the `pcm` feature brings:
//!
//! - [`pcm`] reads interleaved PCM (`s16le`, `f32le`, …, as `parec` and
//!   `arecord` write it) from a file, a pipe or stdin, a buffer at a time,
//!   and [`play`] plays its buffers onto a signal at the sample rate, then
//!   silence (on the core's [`latest_iter`](crate::latest_iter)).
//! - [`Frame`] is a buffer with its number, the shape a capture's signal
//!   holds.
//! - [`Mixer`] mixes clips on numbered channels (each at its own rate,
//!   gain and pan, changed or stopped while playing) and streams; with
//!   `audio` it mixes into an `Output` on a thread of its own.
//! - [`Capture::simulated`] is a capture with no sound card: buffers a
//!   period apart, which a test can [`stall`](Capture::stall) and
//!   [`fail`](Capture::fail), so what an app does on a stall or a failure
//!   is tested in any build.
//!
//! Behind the off-by-default `audio` feature (not built on docs.rs, which
//! has no ALSA headers, so its items are named here by hand), on
//! [cpal](https://docs.rs/cpal) (ALSA on Linux, CoreAudio on macOS, WASAPI
//! on Windows; building it on Linux needs ALSA's headers,
//! `libasound2-dev` or `alsa-lib-devel`):
//!
//! - `input` opens a device and returns a `Signal<Option<Frame>>`: `None`
//!   until the first buffer, then the newest, numbered, so two equal
//!   buffers (digital silence) are still two frames. It has the shape of
//!   [`latest`](crate::latest)'s signal, so a sound card and a reader
//!   thread are one kind of source. The app always gets the newest buffer:
//!   one that arrives while the last is still waiting for the app's thread
//!   replaces it, so a slow frame drops buffers instead of falling behind.
//! - `open` does the same before an app exists, so a missing device
//!   fails before the terminal is taken, and gives a [`Capture`] with a
//!   [`status`](Capture::status) signal (the core's
//!   [`FeedState`](crate::FeedState): running, stalled since a time on the
//!   app's clock, failed, or ended once stopped) to end the app on.
//! - `devices` lists the inputs by `Device` (an id to open, a name to
//!   show), `Device::configs` what each can do, and `picker` is a list
//!   to choose one in the app.
//! - ALSA's complaints on stderr (`ALSA lib conf.c: …`) are kept off the
//!   screen while devices are listed and opened; `messages` has them,
//!   and `Capture::log` sends them to a [`Log`](crate::log::Log).
//!
//! The `pulse` feature adds PulseAudio (and PipeWire's PulseAudio server)
//! as `Host::Pulse`, through cpal's own client, which needs no system
//! library: every source is listed, a sink's monitor among them, and
//! `AudioOptions::latency` sets the server's buffer. The `wav` feature
//! adds [`wav`] (WAV files in) and [`wav_writer`] and [`record`] (out),
//! through hound.
//!
//! ```no_run
//! # #[cfg(feature = "audio")] {
//! use intuituive::audio;
//! use intuituive::prelude::*;
//!
//! for device in audio::devices() {
//!     println!("{} ({}){}", device.name, device.id, if device.default { " default" } else { "" });
//! }
//! App::new(|| {
//!     let samples = audio::input(None, 48_000, 2, 1024).expect("a microphone");
//!     text(move || {
//!         let peak = samples.with(|f| match f {
//!             Some(frame) => frame.samples.iter().flatten().fold(0.0f64, |a, s| a.max(s.abs())),
//!             None => 0.0,
//!         });
//!         format!("peak {peak:.2}")
//!     })
//!     .on_key("q", |cx| cx.quit())
//! })
//! .run()
//! # .unwrap();
//! # }
//! ```

use std::fmt;

#[cfg(all(feature = "audio", target_os = "linux"))]
mod alsa;
#[cfg(feature = "audio")]
mod capture;
mod live;
mod mixer;
#[cfg(feature = "audio")]
mod output;
mod pcm;
#[cfg(feature = "audio")]
mod picker;
mod player;
mod source;
#[cfg(feature = "wav")]
mod wav;

#[cfg_attr(docsrs, doc(cfg(feature = "audio")))]
#[cfg(feature = "audio")]
pub use capture::{
    AudioOptions, Device, DeviceConfig, Host, devices, devices_on, input, messages, open,
};
pub use live::Capture;
pub use mixer::{Mixer, Voice};
#[cfg_attr(docsrs, doc(cfg(feature = "audio")))]
#[cfg(feature = "audio")]
pub use output::{
    Output, OutputOptions, RECORD_AUDIO_ENV, Tap, output, output_devices, output_with,
};
pub use pcm::{Format, Pcm, deinterleave, pcm, play};
#[cfg_attr(docsrs, doc(cfg(feature = "audio")))]
#[cfg(feature = "audio")]
pub use picker::picker;
pub use player::{Player, PlayerOptions, player};
pub use source::{Clip, Source, clip, open_source};
#[cfg_attr(docsrs, doc(cfg(feature = "wav")))]
#[cfg(feature = "wav")]
pub use wav::{
    MAX_WAV_BUFFER, MAX_WAV_CHANNELS, Recording, Wav, WavWriter, record, wav, wav_writer,
};

/// One buffer of samples: one row a channel, each sample from -1 to 1.
pub type Matrix = Vec<Vec<f64>>;

/// A buffer as a capture delivers it: numbered from 1 in the order it was
/// captured, so a watch on the number sees every buffer, two that hold
/// the same samples included. Numbers skip the buffers the app had no
/// time for.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Frame {
    /// Its place among the buffers captured, from 1.
    pub number: u64,
    /// The samples.
    pub samples: Matrix,
}

/// Why sound could not be opened, read or written: a [kind](Self::kind),
/// a message, and the sound system's or the WAV reader's own error as the
/// [`source`](std::error::Error::source) where there is one. That source's
/// type is not promised (cpal's and hound's errors, an `io::Error`), so a
/// bump of either crate is not a change of this type.
///
/// A [`Source`] of an app's own, or an opener given to a
/// [`Player`], makes one with [`new`](Self::new):
///
/// ```
/// use intuituive::audio::{AudioError, AudioErrorKind};
///
/// let error = AudioError::new(AudioErrorKind::Unsupported, "no decoder for .ogg files");
/// assert_eq!(error.kind(), AudioErrorKind::Unsupported);
/// assert_eq!(error.to_string(), "no decoder for .ogg files");
/// ```
#[derive(Clone, Debug)]
pub struct AudioError {
    kind: AudioErrorKind,
    message: String,
    source: Option<std::sync::Arc<dyn std::error::Error + Send + Sync + 'static>>,
}

/// What kind of [`AudioError`] happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioErrorKind {
    /// No device by that name, no default one, or the device went away.
    NotFound,
    /// Not something this build plays, captures or reads: a sample format,
    /// a rate, a file type, a host.
    Unsupported,
    /// The sound system refused: listing devices, reading their
    /// configurations, building or starting a stream.
    Device,
    /// A file could not be read or written, or is not a WAV file.
    File,
    /// More than a documented bound (`MAX_WAV_CHANNELS` (`wav`)
    /// channels).
    Limit,
    /// The audio thread could not start, or stopped.
    Stopped,
    /// Anything else (an app's own source).
    Other,
}

impl AudioError {
    /// An error of `kind` saying `message`, with no source.
    pub fn new(kind: AudioErrorKind, message: impl Into<String>) -> AudioError {
        AudioError {
            kind,
            message: message.into(),
            source: None,
        }
    }

    /// The same error, caused by `source`.
    #[must_use]
    pub fn with_source(
        mut self,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> AudioError {
        self.source = Some(std::sync::Arc::new(source));
        self
    }

    /// What kind of error it is.
    pub fn kind(&self) -> AudioErrorKind {
        self.kind
    }

    /// What went wrong, without the source's text.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AudioError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}

/// An error of `kind` saying `what`.
#[cfg(any(feature = "audio", feature = "wav"))]
fn error(kind: AudioErrorKind, what: impl Into<String>) -> AudioError {
    AudioError::new(kind, what)
}

/// For `map_err`: an error of `kind` saying `what`, caused by the error
/// it is given.
#[cfg(any(feature = "audio", feature = "wav"))]
fn failed<E: std::error::Error + Send + Sync + 'static>(
    kind: AudioErrorKind,
    what: &'static str,
) -> impl FnOnce(E) -> AudioError {
    move |source| AudioError::new(kind, what).with_source(source)
}

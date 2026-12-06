# The sound format (`RRAUDIO1`)

With `Set Audio on` in a tape (or `rich record --audio`), the recorder
records the program's sound: the program writes what it plays into the
directory named by `RICH_RECORD_AUDIO`, as timed PCM streams, and the
recorder puts them on the recording's clock. This page is that stream
format, a promise for the life of rs-rich-record 1.x, decided in
[#956](https://github.com/buchochelliq-labs/rs-rich-cli/issues/956) item 11.
intuiTUIve's audio outputs write it; any program can.

The golden files in `crates/rich-record/tests/formats/rraudio/` must read
the same in every release of 1.x.

## A stream

Each stream is a file of its own in the directory, whose name ends `.pcm`:
a 24-byte header, then the samples as they play.

| Bytes | What |
|---|---|
| 0..8 | The magic `RRAUDIO1`: the format, version 1 |
| 8..12 | Samples a second, `u32` little-endian: 8,000 to 384,000 |
| 12..14 | Channels, `u16` little-endian: 1 to 8 |
| 14..16 | Reserved: zero |
| 16..24 | When the first sample played, in nanoseconds since the Unix epoch, `u64` little-endian |
| 24.. | The samples, interleaved by channel, each a little-endian `f32` |

Sample frame `n` plays `n / rate` seconds after the time in the header. A
program writes its samples as they play, or all at once. A stream cut off
mid-frame (its program ended while writing) keeps its whole frames; a
sample that is not finite reads as silence.

## How the recorder reads it

- Only regular files ending `.pcm` are read, in name order; a link is not
  followed.
- A file whose magic is `RRAUDIO` with another version byte (`RRAUDIO2`) is
  a later version: skipped with a warning, never misread.
- A file that does not start with the magic, whose rate or channels are out
  of range, or whose reserved bytes are not zero, is skipped with a
  warning. The reserved bytes may carry flags in a later version.
- At most 512 MiB of streams are read for a recording; a file that would
  pass it is skipped with a warning.
- The streams are mixed into one track at the highest rate and the most
  channels among them (a stream with fewer channels repeats its last one).
  What played while the recording was hidden (`Hide`) is cut, as the frames
  are. A track longer than 2²⁷ samples (every channel's counted, from the
  video's start) is not kept: the recording has no sound, and a warning
  says why.

An MP4 carries the track as AAC (FFmpeg's `aac` encoder), placed with
`-itsoffset`; the other outputs get a 16-bit PCM WAV beside them that starts
with the video.

## Changing it

A version 1 stream reads the same in every release of 1.x. A new version
gets a new magic (`RRAUDIO2`); a recorder that reads it says so, and keeps
reading version 1.

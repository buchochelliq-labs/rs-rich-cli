# Spectra and warm-ups

Modules for terminal apps that show the outside world: the spectrum of a
sampled signal, and syntax highlighting warmed up before the first frame
needs it. intuiTUIve's scope-tui rebuild uses them, but neither needs
intuiTUIve.

A file manager's plumbing (icons and MIME types, listings, openers, file
operations, the trash, git status, archives, local times and owners) was
here until 0.1.0; it is intuiTUIve's `files` feature now: see
[A file manager's plumbing](../intuituive/plugins.md#a-file-managers-plumbing).

## FFT and spectrum

`rich_ext::dsp` (no feature, no dependencies) has a fast Fourier transform
of any length (radix 2 for a power of two, Bluestein's chirp transform
otherwise), the Hann window, and a magnitude spectrum:

```rust
use rich_ext::dsp::{hann, spectrum};

// (Hz, magnitude) from 0 Hz to the Nyquist frequency, rate / n apart.
let bins = spectrum(&hann(&samples), 48_000.0);
```

`fft(&samples)` returns the complex bins as `(re, im)` pairs, and
`magnitude(bin)` their size. `spectrum_full(samples, rate)` gives every
bin, the mirrored half above the Nyquist frequency too, as scope-tui plots
them. intuiTUIve's `audio::input` (its `audio` feature) gives the samples
to feed it, a buffer at a time.

## Test signals, triggers and notes

The same module makes signals to test a scope with, and finds what one
shows:

```rust
use rich_ext::dsp::{mix, noise, note_hz, partials, tone, trigger, Edge};

let rate = 48_000.0;
let a4 = note_hz("A4").unwrap(); // 440.0
let mut signal = mix()
    .add(0.6, tone(a4, rate))
    .add(0.3, partials(a4 * 1.5, rate, &[1.0, 0.5, 0.25]))
    .add(0.05, noise(7).low_pass(300.0, rate));
let buffer: Vec<f64> = signal.by_ref().take(2048).collect();
// Where to start drawing, so the wave stands still.
let start = trigger(&buffer, 0.0, 4, Edge::Rising).unwrap_or(0);
```

- **`tone(hz, rate)`** is an endless sine (`.amplitude(a)`, `.phase(rad)`)
  whose phase carries on from buffer to buffer; **`partials(hz, rate,
  &amplitudes)`** a note with its overtones, those at or past the Nyquist
  frequency left out; **`noise(seed)`** white noise, the same for the same
  seed, and `.low_pass(hz, rate)` smooths it into a wander. **`mix()`**
  adds sources, each with a gain; all are iterators of samples.
- **`trigger(samples, level, depth, edge)`** finds where the samples
  cross `level` (`Edge::Rising` or `Falling`) and stay past it for
  `depth` samples: an oscilloscope's trigger.
- **`note_hz("C#3")`** is a note's frequency in equal temperament, A4 at
  440 Hz (sharps `#`, flats `b`, octaves -1 to 9, 4 when left out).
  **`NoteTable::ScopeTui.hz("E2")`** reads it as scope-tui's table does:
  octave 0's pitches rounded to the hundredth and doubled, octave 0 when
  left out, so a clone's `--tune` buffer sizes match scope-tui's sample
  for sample (E2 at 48 kHz is 583 samples there, 582 in equal
  temperament).
- **`peak_hz(spectrum)`** is the loudest bin's frequency above 0 Hz,
  refined between bins, and **`nearest_note(hz)`** the note nearest a
  frequency, as `("A", 4, cents)`: a tuner's reading.
- **`bands(spectrum, n, lo_hz, hi_hz)`** gathers a spectrum into `n`
  log-spaced bands, as cava's bars, and **`Falloff::gravity(g)`** keeps
  levels that rise at once and fall faster and faster (`update(&levels)`
  once a frame); `chart::BarSpectrum` draws them.

## Warming up syntax highlighting

Core's default highlighter loads syntect's grammars and themes the first
time anything is highlighted, and compiles a grammar's patterns the first
time they are tried. In a debug build that first highlight takes seconds,
so an interactive app's first Markdown preview stalls. `rich_ext::syntax`
(with the default `syntax` feature) does that work on a worker thread:

```rust
let warming = rich_ext::syntax::preload(&["rust", "markdown", "toml"]);
// … build the app; the first preview finds the grammars loaded.
```

`preload` returns at once with a `Preload` (`is_finished()`, `wait()`);
`preload_with(highlighter, languages, themes)` warms another
[highlighter](code-highlighters.md) and more themes. It works through the
highlighter's public API, so core is unchanged: the state it warms is the
highlighter's own, shared by every `Syntax` and `Markdown` in the process.

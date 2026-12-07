//! A timedemo: replay input against an app as fast as it can draw, and
//! report what each frame cost.
//!
//! Doom's `-timedemo` replays a recorded demo (its inputs only) with no
//! waits and reports frames per second; every Doom port has been compared
//! that way since. [`App::timedemo`] does the same for an intuiTUIve app:
//! a [`Script`] of events and waits runs on the headless
//! [`Driver`](crate::Driver)'s
//! virtual clock, so a `wait` of a minute fires a minute of timers and
//! animation frames at once, and each frame's build and encode time,
//! bytes and painter counts are kept. Any app becomes a benchmark scene
//! with no code, and a slow case becomes a report anyone can run again.
//!
//! The input is a script built in code. A rich-record tape's input can be
//! replayed too: rs-rich-record reads the tape language
//! (`rich_record::tape::parse`), and its key, typing, sleep and resize
//! steps become a [`Script`]'s, as the `timedemo` example does.
//!
//! ```
//! use intuituive::interact::headless::Script;
//! use intuituive::prelude::*;
//!
//! let app = App::new(|| {
//!     let n = signal(0);
//!     text!("count {n}").on_key("+", move |_| n.update(|n| *n += 1))
//! });
//! let demo = app.timedemo(Script::new().keys("+ + +"), 20, 1);
//! // The first frame and one a key.
//! assert_eq!(demo.frames.len(), 4);
//! assert!(demo.bytes() > 0);
//! println!("{demo}");
//! ```

use std::fmt;
use std::time::Duration;

use rich_interact::Event;
use rich_interact::headless::{Script, Step};

use crate::app::App;
use crate::clock::Instant;
use crate::screen::PaintStats;

/// One frame of a [`Timedemo`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DemoFrame {
    /// When it was drawn, on the app's virtual clock.
    pub at: Duration,
    /// Real time the turn took: timers and handlers, the draw and the
    /// encode.
    pub time: Duration,
    /// Real time the widgets took to draw.
    pub draw: Duration,
    /// Real time the painter took to encode.
    pub paint: Duration,
    /// Bytes the frame wrote.
    pub bytes: usize,
    /// The painter's counts.
    pub painted: PaintStats,
}

/// What [`App::timedemo`] measured: every frame drawn, in order.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Timedemo {
    /// The terminal's size the demo ended at.
    pub size: (u16, u16),
    /// Each frame drawn.
    pub frames: Vec<DemoFrame>,
    /// Real time the whole replay took.
    pub elapsed: Duration,
    /// Virtual time the script covered.
    pub covered: Duration,
}

impl Timedemo {
    /// Bytes over every frame.
    pub fn bytes(&self) -> usize {
        self.frames.iter().map(|f| f.bytes).sum()
    }

    /// The painter's counts over every frame.
    pub fn painted(&self) -> PaintStats {
        let mut total = PaintStats::default();
        for frame in &self.frames {
            total.add(&frame.painted);
        }
        total
    }

    /// Real time over every frame: what drawing them took, without the
    /// replay's own bookkeeping.
    pub fn frame_time(&self) -> Duration {
        self.frames.iter().map(|f| f.time).sum()
    }

    /// The mean time a frame took.
    pub fn mean(&self) -> Duration {
        match self.frames.len() {
            0 => Duration::ZERO,
            n => self.frame_time() / n as u32,
        }
    }

    /// The time `share` of the frames (0.5 the median, 0.99 the 99th
    /// percentile) took at most.
    pub fn percentile(&self, share: f64) -> Duration {
        let mut times: Vec<Duration> = self.frames.iter().map(|f| f.time).collect();
        if times.is_empty() {
            return Duration::ZERO;
        }
        times.sort_unstable();
        let at = ((times.len() - 1) as f64 * share.clamp(0.0, 1.0)).round() as usize;
        times[at]
    }

    /// The slowest frame's time.
    pub fn worst(&self) -> Duration {
        self.frames.iter().map(|f| f.time).max().unwrap_or_default()
    }

    /// Frames a second, as fast as they could be drawn.
    pub fn fps(&self) -> f64 {
        let secs = self.frame_time().as_secs_f64();
        if secs > 0.0 {
            self.frames.len() as f64 / secs
        } else {
            0.0
        }
    }
}

impl fmt::Display for Timedemo {
    /// One line, as Doom prints it, then the counts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let p = self.painted();
        writeln!(
            f,
            "{} frames in {:.1} ms ({:.0} fps); mean {:.1} µs, p50 {:.1}, p99 {:.1}, \
             worst {:.1} µs, at {}x{}",
            self.frames.len(),
            self.frame_time().as_secs_f64() * 1e3,
            self.fps(),
            self.mean().as_secs_f64() * 1e6,
            self.percentile(0.5).as_secs_f64() * 1e6,
            self.percentile(0.99).as_secs_f64() * 1e6,
            self.worst().as_secs_f64() * 1e6,
            self.size.0,
            self.size.1,
        )?;
        write!(
            f,
            "{} bytes: {} moves, {} styles, {} text, {} other; \
             cells {} compared, {} written, {} elided",
            self.bytes(),
            p.move_bytes,
            p.style_bytes,
            p.text_bytes,
            p.other_bytes,
            p.compared,
            p.written,
            p.elided,
        )
    }
}

/// The shortest step the virtual clock takes while something keeps asking
/// to be drawn: a frame at 1,000 fps, so an app that animates without a
/// timer still moves on.
const MIN_STEP: Duration = Duration::from_millis(1);

impl App {
    /// Replay `script` against the app at `width` x `height` on the
    /// headless driver's virtual clock, with no waits, and report every
    /// frame: its time, bytes and painter counts (see the
    /// [module docs](crate::timedemo)). A `wait` runs the timers and
    /// animations that fall inside it, a frame each time one is due. The
    /// replay ends with the script, or when the app quits.
    pub fn timedemo(self, script: Script, width: u16, height: u16) -> Timedemo {
        let mut driver = self.driver(width, height);
        let mut demo = Timedemo {
            size: (width, height),
            ..Timedemo::default()
        };
        let mut now = Duration::ZERO;
        let started = Instant::now();
        let frame = |driver: &mut crate::Driver, now: Duration, demo: &mut Timedemo| {
            let started = Instant::now();
            driver.update(now);
            let out = driver.render();
            let time = started.elapsed();
            if let Some(out) = out {
                let stats = driver.stats();
                demo.frames.push(DemoFrame {
                    at: now,
                    time,
                    draw: stats.draw,
                    paint: stats.paint,
                    bytes: out.len(),
                    painted: stats.painted,
                });
            }
        };
        frame(&mut driver, now, &mut demo);
        for step in script {
            if driver.is_done() {
                break;
            }
            match step {
                Step::Event(event) => {
                    if let Event::Resize { columns, rows } = event {
                        demo.size = (columns, rows);
                    }
                    driver.event(event);
                    frame(&mut driver, now, &mut demo);
                }
                Step::Wait(wait) => {
                    let end = now + wait;
                    while now < end && !driver.is_done() {
                        let next = driver.timeout(now).max(MIN_STEP);
                        now = (now + next).min(end);
                        frame(&mut driver, now, &mut demo);
                    }
                }
                _ => {}
            }
        }
        demo.elapsed = started.elapsed();
        demo.covered = now;
        let _ = driver.finish();
        demo
    }
}

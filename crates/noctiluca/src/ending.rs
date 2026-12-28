//! A signal that ends the binary while no session is live: `--dump`, a
//! browser still starting, ssh asking for a password. The tabs stop, their
//! browsers end and the temporary profiles go, and then the signal does
//! what it would have done, so the exit status is that signal's.
//!
//! While a session is live rs-rich-interact's handlers are in place of
//! these: they give the terminal back, run the same way out and raise the
//! signal again, which comes here.
#![allow(unsafe_code)] // `signal`, `write` and `raise`, each noted.

use std::os::fd::IntoRawFd;
use std::os::raw::c_int;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const SIGNALS: [c_int; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

/// Where the handler writes a signal's number (-1 before [`watch`]).
static PIPE: AtomicI32 = AtomicI32::new(-1);
/// A signal is ending the process.
static ENDING: AtomicBool = AtomicBool::new(false);

/// The handler: async-signal-safe, one byte to a socket that never blocks.
/// The first is all that is read, so no write finds it full and `errno`
/// stays as the interrupted code had it.
extern "C" fn on_signal(signal: c_int) {
    let byte = signal as u8;
    // SAFETY: `write` is async-signal-safe; one byte from `byte`.
    let _ = unsafe { libc::write(PIPE.load(Ordering::SeqCst), (&raw const byte).cast(), 1) };
}

/// From now on, run `way_out` before a signal ends the process. A signal
/// that is ignored (`nohup`'s SIGHUP) stays ignored. Called once.
pub(crate) fn watch(way_out: fn()) {
    let Ok((mut read, write)) = UnixStream::pair() else {
        return;
    };
    let ready = write.set_nonblocking(true).is_ok()
        && std::thread::Builder::new()
            .name("noctiluca-signals".into())
            .spawn(move || {
                let mut byte = [0u8];
                if std::io::Read::read_exact(&mut read, &mut byte).is_err() {
                    return;
                }
                begin();
                way_out();
                let signal = c_int::from(byte[0]);
                // SAFETY: the default action back, then the signal, on this
                // thread, which blocks none.
                unsafe {
                    libc::signal(signal, libc::SIG_DFL);
                    libc::raise(signal);
                }
            })
            .is_ok();
    if !ready {
        return;
    }
    PIPE.store(write.into_raw_fd(), Ordering::SeqCst);
    for signal in SIGNALS {
        // SAFETY: a handler that only writes to a socket; an ignored signal
        // is put back.
        unsafe {
            let handler = on_signal as extern "C" fn(c_int) as libc::sighandler_t;
            if libc::signal(signal, handler) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
}

/// A signal is ending the process: [`wait`] waits for it from now on.
pub(crate) fn begin() {
    ENDING.store(true, Ordering::SeqCst);
}

/// Wait for the signal that is ending the process, if one is: what `main`
/// would say or return meanwhile (the browser it waited for has stopped)
/// is not how the run ended.
pub(crate) fn wait() {
    while ENDING.load(Ordering::SeqCst) {
        std::thread::park();
    }
}

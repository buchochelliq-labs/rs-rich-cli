//! A signal handle read on a thread other than its app's always panics,
//! with a message that names the threads, even when that thread runs an
//! app of its own whose runtime holds a value of the same type at the
//! same place. A handle of a dropped app says so.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;

use intuituive::prelude::*;

fn message(payload: Box<dyn std::any::Any + Send>) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

#[test]
fn a_handle_read_on_another_apps_thread_panics_and_names_the_threads() {
    // An app on this thread with a `u32` signal.
    let (send, receive) = mpsc::channel();
    let app = App::new(move || {
        send.send(signal(7u32)).unwrap();
        label("")
    });
    let handle = receive.recv().unwrap();
    // Another thread runs its own app, with a `u32` signal made the same
    // way: the same slot, the same type.
    let result = std::thread::spawn(move || {
        let (send, receive) = mpsc::channel();
        let other = App::new(move || {
            send.send(signal(99u32)).unwrap();
            label("")
        });
        let own = receive.recv().unwrap();
        let read = catch_unwind(AssertUnwindSafe(|| handle.get()));
        assert_eq!(own.get_untracked(), 99, "its own signal reads as before");
        drop(other);
        (own, read)
    })
    .join()
    .unwrap();
    drop(app);
    let (own, read) = result;
    assert_ne!(own, handle, "handles of two apps are never equal");
    let message = message(read.expect_err("reading another thread's signal panics"));
    assert!(message.contains("was used on thread"), "{message}");
    assert!(message.contains("Proxy"), "{message}");
}

#[test]
fn a_handle_read_on_a_thread_without_an_app_panics() {
    let (send, receive) = mpsc::channel();
    let app = App::new(move || {
        send.send(signal(String::from("x"))).unwrap();
        label("")
    });
    let handle = receive.recv().unwrap();
    let read = std::thread::spawn(move || catch_unwind(AssertUnwindSafe(|| handle.get())))
        .join()
        .unwrap();
    drop(app);
    let message = message(read.expect_err("reading on another thread panics"));
    assert!(message.contains("was used on thread"), "{message}");
}

#[test]
fn a_handle_of_a_dropped_app_says_so() {
    let (send, receive) = mpsc::channel();
    let app = App::new(move || {
        send.send(signal(1u8)).unwrap();
        label("")
    });
    let handle = receive.recv().unwrap();
    drop(app);
    let read = catch_unwind(AssertUnwindSafe(|| handle.get()));
    let message = message(read.expect_err("reading a dropped app's signal panics"));
    assert!(message.contains("after its app was dropped"), "{message}");
}

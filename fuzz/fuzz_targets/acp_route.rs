//! rs-rich-acp's reader: arbitrary lines from the agent, routed to a client
//! that answers every request at once, with small limits so the size and
//! concurrency bounds are reached. No input may panic, and every request
//! the client can read is answered once.
#![no_main]

use std::io::{Cursor, Write};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use libfuzzer_sys::fuzz_target;
use rich_acp::{
    Client, Connection, ConnectionOptions, RequestContext, RequestPermissionRequest,
    RequestPermissionResponse, RpcError,
};
use rich_fuzz::MAX_PARSE_INPUT;
use serde_json::Value;

/// The largest message read here.
const MAX_MESSAGE: usize = 1024;

struct Quiet;

impl Client for Quiet {
    fn request_permission(
        &self,
        _: &RequestContext,
        _: RequestPermissionRequest,
    ) -> Result<RequestPermissionResponse, RpcError> {
        Ok(RequestPermissionResponse::cancelled())
    }
}

/// What the client writes, kept.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The lines of `data` as the connection reads them: those within the
/// size limit, and how many are past it.
fn lines(data: &[u8]) -> (Vec<&[u8]>, usize) {
    let all: Vec<&[u8]> = data.split_inclusive(|&b| b == b'\n').collect();
    let over = all.iter().filter(|line| line.len() > MAX_MESSAGE).count();
    (
        all.into_iter()
            .filter(|line| line.len() <= MAX_MESSAGE)
            .collect(),
        over,
    )
}

/// How many lines the connection reads as a request: JSON, an object with
/// a string `method` and an `id`.
fn requests(lines: &[&[u8]]) -> usize {
    lines
        .iter()
        .filter_map(|line| serde_json::from_str::<Value>(String::from_utf8_lossy(line).trim()).ok())
        .filter(|message| {
            message.get("method").is_some_and(Value::is_string) && message.get("id").is_some()
        })
        .count()
}

/// The answers written so far: to requests read, and to oversized ones.
fn answers(sink: &Sink) -> (usize, usize) {
    let written = sink.0.lock().unwrap().clone();
    let mut read = 0;
    let mut oversized = 0;
    for line in written
        .split(|&b| b == b'\n')
        .filter(|line| !line.is_empty())
    {
        let answer: Value = serde_json::from_slice(line).expect("an answer is JSON");
        let message = answer["error"]["message"].as_str().unwrap_or("");
        if message.starts_with("the message is larger than") {
            oversized += 1;
        } else {
            read += 1;
        }
    }
    (read, oversized)
}

fuzz_target!(|data: &[u8]| {
    let data = &data[..data.len().min(MAX_PARSE_INPUT)];
    let sink = Sink::default();
    let options = ConnectionOptions::default()
        .max_message_bytes(MAX_MESSAGE)
        .max_log_line_bytes(64)
        .max_concurrent_requests(4);
    let connection =
        Connection::from_streams_with(Cursor::new(data.to_vec()), sink.clone(), Quiet, options)
            .expect("the reader starts");
    let (read, over) = lines(data);
    let expected = requests(&read);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (answered, oversized) = answers(&sink);
        assert!(
            answered <= expected,
            "{answered} answers to {expected} requests"
        );
        assert!(
            oversized <= over,
            "{oversized} answers to {over} oversized lines"
        );
        if connection.is_closed() && answered == expected {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{answered} of {expected} requests answered"
        );
        thread::sleep(Duration::from_millis(1));
    }
});

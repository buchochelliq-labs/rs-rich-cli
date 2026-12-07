//! Noctiluca's control socket requests (#961 item 17): a request line as
//! the server reads it, its `open` address checked as the socket checks
//! it, a reply made visible as it leaves, and `noctiluca action`'s words.
#![no_main]

use libfuzzer_sys::fuzz_target;
use noctiluca::__private::control::socket::Request;
use noctiluca::__private::control::{opens, parse_action, visible_json};
use noctiluca::config::Config;
use rich_fuzz::{MAX_PARSE_INPUT, text};

fuzz_target!(|data: &[u8]| {
    let line = text(data, MAX_PARSE_INPUT);
    if let Ok(request) = Request::parse(&line) {
        if let Some(url) = request.args.get("url").and_then(|u| u.as_str()) {
            let destination = Config::default().destination(url, "about:blank", &[]);
            let _ = opens(&destination, &["file".to_string()]);
        }
        let _ = visible_json(request.args);
    }
    let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let _ = parse_action(&words);
});

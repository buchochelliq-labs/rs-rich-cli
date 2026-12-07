//! Noctiluca's files (#961 item 17): `config.toml` through `Config::parse`
//! (then the address bar's rules on a word of it), and `bookmarks.toml`
//! through the bookmarks reader.
#![no_main]

use libfuzzer_sys::fuzz_target;
use noctiluca::bookmarks::Bookmarks;
use noctiluca::config::Config;
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

fuzz_target!(|data: &[u8]| {
    let (which, data) = take_byte(data);
    let input = text(data, MAX_PARSE_INPUT);
    if which & 1 == 0 {
        if let Ok(config) = Config::parse(&input) {
            let word = input.split_whitespace().next().unwrap_or_default();
            let _ = config.destination(word, "https://example.com/", &[]);
            let _ = config.destination(&format!("{word} words"), "about:blank", &[]);
        }
    } else if let Ok(marks) = Bookmarks::parse(&input, None) {
        let config = Config::default();
        for mark in marks.items() {
            if let Some(keyword) = &mark.keyword {
                let _ = config.destination(&format!("{keyword} x"), "about:blank", marks.items());
            }
        }
    }
});

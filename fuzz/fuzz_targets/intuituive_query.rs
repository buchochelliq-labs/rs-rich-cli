//! intuiTUIve's query language (`query::parse`), then the query matched
//! against a record with text, fields of each kind and tags.
#![no_main]

use intuituive::query::{self, Grammar, Kind, Record, TextMatch, Value};
use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};

struct Row;

impl Record for Row {
    fn field(&self, name: &str) -> Option<Value> {
        match name {
            "project" => Some(Value::from("home.garden")),
            "cpu" => Some(Value::Number(12.5)),
            "done" => Some(Value::Bool(false)),
            _ => None,
        }
    }

    fn text(&self) -> String {
        "Plant the bulbs".to_string()
    }

    fn tags(&self) -> Vec<String> {
        vec!["next".to_string()]
    }
}

fuzz_target!(|data: &[u8]| {
    let grammar = Grammar::new()
        .field("project", Kind::Text)
        .matching(TextMatch::Prefix)
        .alias("proj", "project")
        .field("cpu", Kind::Number)
        .field("due", Kind::Date)
        .field("done", Kind::Bool)
        .lenient();
    if let Ok(query) = query::parse(&text(data, MAX_PARSE_INPUT), &grammar) {
        let _ = query.matches(&Row);
    }
});

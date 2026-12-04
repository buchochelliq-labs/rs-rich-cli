//! The direct route (#951 item 8): a crate that depends on rs-rich-macros and
//! on rs-rich-ext *without* ext's `macros` feature, and names the macros as
//! `rich_macros::…`. rs-rich-macros's own dev-dependency on rs-rich-ext is
//! exactly that, so every macro is used here the way such a crate would.

use rich_ext::derive::RichRecord as _;
use rich_ext::inspect::Inspectable as _;
use rich_macros::{Inspectable, RichRecord, inspect, markup, richf, style, theme_key};

fn plain(renderable: &dyn rich::Renderable) -> String {
    rich::Console::builder()
        .width(40)
        .build()
        .render_to_string(renderable)
}

#[test]
fn the_function_like_macros() {
    let name = "[x]";
    assert_eq!(richf!("[bold]{name}[/] {}", 2).plain(), "[x] 2");
    assert_eq!(markup!("[green]ok[/]"), "[green]ok[/]");
    assert_eq!(style!("italic"), rich::Style::parse("italic").unwrap());
    assert_eq!(theme_key!("repr.number"), "repr.number");
}

#[derive(RichRecord)]
#[rich(title = "Job")]
struct Job {
    id: u32,
    #[rich(style = "repr.number")]
    tries: u8,
}

#[test]
fn derive_rich_record() {
    let job = Job { id: 7, tries: 2 };
    assert_eq!(plain(&job), "Job\nid:    7\ntries: 2");
    assert_eq!(job.rich_record().1.len(), 2);
}

/// A queue.
#[derive(Debug, Inspectable)]
#[inspect(methods)]
struct Queue {
    pub len: usize,
}

#[inspect]
impl Queue {
    /// Whether it is empty.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[test]
fn derive_inspectable_and_inspect() {
    let queue = Queue { len: 3 };
    assert!(!queue.is_empty());
    assert_eq!(queue.inspect_type().doc, " A queue.");
    assert_eq!(queue.inspect_methods()[0].name, "is_empty");
    let report = plain(&rich_ext::Inspect::new(&queue).methods(true));
    assert!(report.contains("is_empty"), "{report}");
}

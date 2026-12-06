//! `:micro:name:` markup: the scanner through the pre-parse path
//! (`render_markup`, `PreparedMarkup`), the after-parse path (`expand`) and
//! Markdown (`PreparedMarkdown`) over the built-in library, then the text
//! drawn. The first byte is the width.
#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use rich::text::Text;
use rich_fuzz::{MAX_RENDER_INPUT, console, render, take_byte, text};
use rich_micro::{
    FallbackPreference, MicroRegistry, PreparedMarkdown, PreparedMarkup, expand, render_markup,
};

fn registry() -> &'static MicroRegistry {
    static REGISTRY: OnceLock<MicroRegistry> = OnceLock::new();
    REGISTRY.get_or_init(MicroRegistry::builtin)
}

fuzz_target!(|data: &[u8]| {
    let (width, rest) = take_byte(data);
    let source = text(rest, MAX_RENDER_INPUT);
    let (parsed, diagnostics) = render_markup(
        &console(width),
        &source,
        registry(),
        FallbackPreference::Emoji,
    );
    for diagnostic in &diagnostics {
        let _ = diagnostic.to_string();
    }
    render(width, &parsed);
    let (expanded, _) = expand(&Text::new(&source), registry(), FallbackPreference::Text);
    render(width, &expanded);
    let prepared = PreparedMarkup::new(&source, registry(), FallbackPreference::Alt);
    if let Ok(parsed) = rich::markup::render(prepared.markup()) {
        render(width, &prepared.finish(&parsed));
    }
    let markdown = PreparedMarkdown::new(&source, registry(), FallbackPreference::Emoji);
    render(
        width,
        &markdown.view(rich::markdown::Markdown::new(markdown.source())),
    );
});

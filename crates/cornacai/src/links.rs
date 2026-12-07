//! Links in the agent's Markdown ([the design note]'s rule 6: a link opens
//! only on the user's action, with its whole target shown).
//!
//! The terminal shows a hyperlink's text, not where it goes, and opens any
//! scheme it knows on a click (`file:`, an editor's or an app's own). So
//! before an answer, a thought or a plan renders:
//!
//! - a link to `http`, `https` or `mailto` stays a hyperlink, and when its
//!   text is not its target, the target follows it in brackets;
//! - a link to anything else becomes plain text: its text, then its target
//!   in brackets;
//! - an image is a link to its source, by the same rules.
//!
//! [the design note]: https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/cornacai.md

use std::ops::Range;

use pulldown_cmark::{Event, LinkType, Options, Parser, Tag, TagEnd};

/// Whether a hyperlink to `target` may be made: `http`, `https` and
/// `mailto` only, whatever the case.
fn allowed(target: &str) -> bool {
    let Some((scheme, _)) = target.split_once(':') else {
        return false;
    };
    ["http", "https", "mailto"]
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
}

/// `text` as Markdown that renders as itself: ASCII punctuation escaped,
/// line breaks and other controls left out.
fn literal(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
            out.push(c);
        } else if !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// One link or image at the top level of the source: where it is, where
/// its text is, its target, its text as plain text, and its kind.
struct Found {
    whole: Range<usize>,
    label: Option<Range<usize>>,
    target: String,
    plain: String,
    autolink: bool,
}

/// `markdown` with its links made safe to show, as the module says.
pub(crate) fn safe_links(markdown: &str) -> String {
    if !markdown.contains(['[', '<']) {
        return markdown.to_string();
    }
    let mut found: Vec<Found> = Vec::new();
    let mut depth = 0usize;
    let mut open: Option<Found> = None;
    for (event, range) in Parser::new_ext(markdown, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            })
            | Event::Start(Tag::Image {
                link_type,
                dest_url,
                ..
            }) => {
                if depth == 0 {
                    open = Some(Found {
                        whole: range,
                        label: None,
                        target: dest_url.to_string(),
                        plain: String::new(),
                        autolink: matches!(link_type, LinkType::Autolink | LinkType::Email),
                    });
                }
                depth += 1;
            }
            Event::End(TagEnd::Link) | Event::End(TagEnd::Image) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(link) = open.take()
                {
                    found.push(link);
                }
            }
            event if depth > 0 => {
                if let Some(link) = open.as_mut() {
                    link.label = Some(match link.label.take() {
                        Some(label) => label.start.min(range.start)..label.end.max(range.end),
                        None => range.clone(),
                    });
                    if let Event::Text(text) | Event::Code(text) = &event {
                        link.plain.push_str(text);
                    }
                }
            }
            _ => {}
        }
    }
    if found.is_empty() {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len() + 32);
    let mut at = 0;
    for link in found {
        if link.whole.start < at {
            continue;
        }
        out.push_str(&markdown[at..link.whole.start]);
        let same = link.autolink || link.plain.trim() == link.target.trim();
        let label = link.label.clone().map(|r| &markdown[r]).unwrap_or_default();
        match (allowed(&link.target), same) {
            (true, true) => out.push_str(&markdown[link.whole.clone()]),
            (true, false) => {
                out.push_str(&markdown[link.whole.clone()]);
                out.push_str(&format!(" ({})", literal(&link.target)));
            }
            (false, true) => out.push_str(&literal(&link.target)),
            (false, false) => {
                if !label.trim().is_empty() {
                    out.push_str(&safe_links(label));
                    out.push(' ');
                }
                out.push_str(&format!("({})", literal(&link.target)));
            }
        }
        at = link.whole.end;
    }
    out.push_str(&markdown[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_link_keeps_its_hyperlink_and_shows_where_it_goes() {
        assert_eq!(
            safe_links("See [the docs](https://example.com/x)."),
            "See [the docs](https://example.com/x) (https\\:\\/\\/example\\.com\\/x)."
        );
        // Its text is its target: nothing to add.
        assert_eq!(safe_links("<https://example.com>"), "<https://example.com>");
        assert_eq!(
            safe_links("[https://example.com](https://example.com)"),
            "[https://example.com](https://example.com)"
        );
    }

    #[test]
    fn another_scheme_is_plain_text_with_its_target() {
        assert_eq!(
            safe_links("Open [the file](file:///etc/passwd) now."),
            "Open the file (file\\:\\/\\/\\/etc\\/passwd) now."
        );
        assert_eq!(
            safe_links("[run](vscode://cmd?x)"),
            "run (vscode\\:\\/\\/cmd\\?x)"
        );
        assert_eq!(safe_links("<ssh://host>"), "ssh\\:\\/\\/host");
    }

    #[test]
    fn reference_links_and_images_follow_the_same_rules() {
        let text = "[docs][d]\n\n[d]: javascript:alert(1)\n";
        assert!(safe_links(text).starts_with("docs (javascript\\:alert\\(1\\))"));
        assert_eq!(
            safe_links("![logo](https://example.com/a.png)"),
            "![logo](https://example.com/a.png) (https\\:\\/\\/example\\.com\\/a\\.png)"
        );
    }

    #[test]
    fn code_and_plain_text_are_left_alone() {
        for text in ["`[a](file:x)`", "no links here", "a < b and [c]", ""] {
            assert_eq!(safe_links(text), text);
        }
    }
}

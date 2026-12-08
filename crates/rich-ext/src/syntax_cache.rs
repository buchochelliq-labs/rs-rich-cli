//! Parse reuse for syntect: [`CachingSyntectHighlighter`] ([DIVERGENCES §23](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#23-optional-syntax-parse-reuse-syntax-cache)).
//!
//! Not part of upstream `rich`. Until 0.1.0 this was rs-rich's off-by-default
//! `syntax-cache` feature; it moved here, behind rs-rich-ext's
//! `syntax-cache` feature, as a [`CodeHighlighter`] a console is given through
//! [`ConsoleCodeHighlighting`](rich::protocol::ConsoleCodeHighlighting). With
//! the feature on, the extension registry's `syntect` highlighter is this one,
//! so [`ExtensionRegistry::install`](crate::ExtensionRegistry::install) puts it
//! on a console.
//!
//! It highlights exactly as rs-rich's [`SyntectHighlighter`] does: the same
//! grammars, themes, spans and styles. It only parses less: an exact repeated
//! line may reuse the operations syntect parsed for it before, when the parser
//! state before and after it equals one reference state captured after a first
//! line of at most 4096 bytes. A longer first line turns caching off. No later
//! live state is cloned, and the cache holds operations, never parser states, so
//! a large heredoc opener is not copied once per body line. At most 64 lines are
//! cached, each at most 4096 bytes and 256 operations. Upstream's `ansi_dark`
//! and `ansi_light` themes, and an unknown theme, go to [`SyntectHighlighter`]
//! uncached.
//!
//! ```
//! use rich::protocol::{CodeHighlighter, ConsoleCodeHighlighting};
//! use rich::{Console, Syntax, SyntectHighlighter};
//! use rich_ext::syntax_cache::CachingSyntectHighlighter;
//!
//! let code = "let x = 1;\nlet x = 1;\n";
//! let cached = CachingSyntectHighlighter::new().highlight(code, Some("rust"), "base16-ocean.dark");
//! let direct = SyntectHighlighter::new().highlight(code, Some("rust"), "base16-ocean.dark");
//! assert_eq!(cached, direct);
//!
//! let mut console = Console::builder().width(30).force_terminal(true).build();
//! console.set_code_highlighting(Some(CachingSyntectHighlighter::code_highlighting(None)));
//! let out = console.render_to_string(&Syntax::new(code, "rust"));
//! assert!(out.contains("let"));
//! ```

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use rich::protocol::{
    CodeHighlighter, CodeHighlighting, HighlightError, HighlightSpan, HighlightedCode,
    HighlightedLine,
};
use rich::{Color, Style, SyntectHighlighter};
use syntect::highlighting::{
    Color as SynColor, FontStyle, HighlightIterator, HighlightState, Highlighter,
    Style as SynStyle, Theme, ThemeSet,
};
use syntect::parsing::{ParseState, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// rs-rich's [`SyntectHighlighter`], with repeated lines' parses reused. See
/// the [module docs](self).
#[derive(Clone, Copy, Debug, Default)]
pub struct CachingSyntectHighlighter;

impl CachingSyntectHighlighter {
    /// The highlighter.
    pub fn new() -> Self {
        CachingSyntectHighlighter
    }

    /// One shared instance.
    pub fn shared() -> Arc<dyn CodeHighlighter> {
        static SHARED: OnceLock<Arc<dyn CodeHighlighter>> = OnceLock::new();
        SHARED
            .get_or_init(|| Arc::new(CachingSyntectHighlighter))
            .clone()
    }

    /// A console's default code highlighting with this highlighter and
    /// `theme` (`None`: its default theme), for
    /// [`ConsoleCodeHighlighting::set_code_highlighting`](rich::protocol::ConsoleCodeHighlighting::set_code_highlighting).
    pub fn code_highlighting(theme: Option<String>) -> CodeHighlighting {
        CodeHighlighting {
            highlighter: Self::shared(),
            theme,
        }
    }
}

// The same sets rs-rich's syntect adapter loads: syntect's defaults.
fn syntax_set() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme_set() -> &'static ThemeSet {
    static SET: OnceLock<ThemeSet> = OnceLock::new();
    SET.get_or_init(ThemeSet::load_defaults)
}

/// A language by token (name) or extension; plain text otherwise, as
/// rs-rich's adapter resolves it.
fn resolve(language: Option<&str>) -> &'static SyntaxReference {
    let syntaxes = syntax_set();
    language
        .and_then(|lang| {
            syntaxes
                .find_syntax_by_token(lang)
                .or_else(|| syntaxes.find_syntax_by_extension(lang))
        })
        .unwrap_or_else(|| syntaxes.find_syntax_plain_text())
}

fn to_color(c: SynColor) -> Color {
    Color::from_rgb(c.r, c.g, c.b)
}

/// A syntect style as rs-rich's adapter converts it.
fn to_style(s: SynStyle) -> Style {
    let mut style = Style::new()
        .with_color(to_color(s.foreground))
        .with_bgcolor(to_color(s.background));
    if s.font_style.contains(FontStyle::BOLD) {
        style = style.combine(&Style::parse("bold").expect("valid style"));
    }
    if s.font_style.contains(FontStyle::ITALIC) {
        style = style.combine(&Style::parse("italic").expect("valid style"));
    }
    if s.font_style.contains(FontStyle::UNDERLINE) {
        style = style.combine(&Style::parse("underline").expect("valid style"));
    }
    style
}

impl CodeHighlighter for CachingSyntectHighlighter {
    fn highlight(
        &self,
        code: &str,
        language: Option<&str>,
        theme: &str,
    ) -> Result<HighlightedCode, HighlightError> {
        let Some(syn_theme) = theme_set().themes.get(theme) else {
            // The ANSI themes, and the error for an unknown one.
            return SyntectHighlighter.highlight(code, language, theme);
        };
        let background = syn_theme.settings.background.map(to_color);
        let mut default_style = Style::new();
        if let Some(bg) = &background {
            default_style = default_style.with_bgcolor(bg.clone());
        }
        let syntaxes = syntax_set();
        let mut highlighter = CachedHighlighter::new(resolve(language), syn_theme);

        let mut lines = Vec::new();
        for line in LinesWithEndings::from(code) {
            let body = line.strip_suffix('\n').map_or(line.len(), str::len);
            let mut highlighted = HighlightedLine::default();
            let mut position = 0usize;
            // A line syntect fails on keeps no spans and renders unstyled.
            for (style, token) in highlighter
                .highlight_line(line, syntaxes)
                .unwrap_or_default()
            {
                let style = to_style(style);
                let start = position;
                position += token.len();
                if token.ends_with('\n') {
                    highlighted.newline_style = Some(style.clone());
                }
                let end = position.min(body);
                if end > start {
                    highlighted.spans.push(HighlightSpan {
                        range: start..end,
                        style,
                    });
                }
            }
            lines.push(highlighted);
        }
        // `code.split('\n')` has one more element than `LinesWithEndings`
        // yields when the code is empty or ends with a newline.
        if code.is_empty() || code.ends_with('\n') {
            lines.push(HighlightedLine::default());
        }
        Ok(HighlightedCode::new(lines)
            .background(background)
            .default_style(default_style))
    }

    fn default_theme(&self) -> &str {
        SyntectHighlighter.default_theme()
    }

    fn themes(&self) -> Vec<String> {
        SyntectHighlighter.themes()
    }

    fn languages(&self) -> Vec<String> {
        SyntectHighlighter.languages()
    }

    fn language_for_path(&self, path: &Path) -> Option<String> {
        SyntectHighlighter.language_for_path(path)
    }

    fn token_style(&self, theme: &str, token: &str) -> Option<Style> {
        SyntectHighlighter.token_style(theme, token)
    }
}

/// syntect's `HighlightLines`, reusing the parse of an exact repeated line
/// whose parser state before and after it is the reference state.
struct CachedHighlighter<'theme, 'code> {
    highlighter: Highlighter<'theme>,
    highlight_state: HighlightState,
    parse_state: ParseState,
    reference_state: Option<ParseState>,
    first_line: bool,
    cache: HashMap<&'code str, Vec<(usize, ScopeStackOp)>>,
}

impl<'theme, 'code> CachedHighlighter<'theme, 'code> {
    fn new(syntax: &SyntaxReference, theme: &'theme Theme) -> Self {
        let highlighter = Highlighter::new(theme);
        let highlight_state = HighlightState::new(&highlighter, ScopeStack::new());
        Self {
            highlighter,
            highlight_state,
            parse_state: ParseState::new(syntax),
            reference_state: None,
            first_line: true,
            cache: HashMap::new(),
        }
    }

    fn highlight_line(
        &mut self,
        line: &'code str,
        syntaxes: &SyntaxSet,
    ) -> Result<Vec<(SynStyle, &'code str)>, syntect::Error> {
        let at_reference = self.reference_state.as_ref() == Some(&self.parse_state);
        if at_reference && let Some(ops) = self.cache.get(line) {
            return Ok(HighlightIterator::new(
                &mut self.highlight_state,
                ops,
                line,
                &self.highlighter,
            )
            .collect());
        }
        let candidate = at_reference && line.len() <= 4096 && self.cache.len() < 64;
        let first_line = std::mem::replace(&mut self.first_line, false);
        let ops = self.parse_state.parse_line(line, syntaxes)?;
        // Take at most one snapshot, derived from a small first source line.
        // Never clone later states: they may retain multi-megabyte openers.
        // Cache entries contain operations only, never captured parser states.
        if first_line && line.len() <= 4096 {
            self.reference_state = Some(self.parse_state.clone());
        }
        let ranges =
            HighlightIterator::new(&mut self.highlight_state, &ops, line, &self.highlighter)
                .collect();
        if candidate && self.reference_state.as_ref() == Some(&self.parse_state) && ops.len() <= 256
        {
            self.cache.insert(line, ops);
        }
        Ok(ranges)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntect::easy::HighlightLines;

    const DEFAULT_THEME: &str = "base16-ocean.dark";

    /// Repeated bytes can occur in radically different parser states: first-line
    /// rules, captured delimiters and embedded language contexts.
    const CASES: [(&str, &str); 6] = [
        (
            "rust",
            "let x = 1;\n/*\nlet x = 1;\n*/\nlet x = 1;\nlet x = 1;\n",
        ),
        (
            "rust",
            "let s = r###\"\nvalue\n\"##;\nvalue\n\"###;\nvalue\nvalue",
        ),
        (
            "python",
            "#!/usr/bin/env python3\nx = 1\ns = \"\"\"\nx = 1\n\"\"\"\nx = 1\nx = 1\n",
        ),
        ("ruby", "s = <<ONE\nvalue\nTWO\nvalue\nONE\nvalue\nvalue\n"),
        (
            "html",
            "value\n<script>\nvalue\nlet x = 1;\nlet x = 1;\n</script>\nvalue\nvalue\n",
        ),
        (
            "yaml",
            "key: |\n  value\n  value\nother: value\nother: value",
        ),
    ];

    #[test]
    fn cached_parsing_matches_live_syntect_states() {
        let syntaxes = syntax_set();
        for theme in theme_set().themes.values() {
            for (language, code) in CASES {
                let syntax = syntaxes.find_syntax_by_token(language).unwrap();
                let mut cached = CachedHighlighter::new(syntax, theme);
                let mut direct = HighlightLines::new(syntax, theme);
                for line in LinesWithEndings::from(code) {
                    assert_eq!(
                        cached.highlight_line(line, syntaxes).unwrap(),
                        direct.highlight_line(line, syntaxes).unwrap(),
                        "language {language}, line {line:?}",
                    );
                }
            }
        }
    }

    /// The whole highlighter against rs-rich's, theme by theme, the ANSI pair
    /// and an unknown theme included.
    #[test]
    fn highlights_exactly_as_the_uncached_syntect_highlighter() {
        let mut themes = SyntectHighlighter.themes();
        themes.push("no-such-theme".into());
        for theme in &themes {
            for (language, code) in CASES {
                for language in [Some(language), Some("no-such-language"), None] {
                    assert_eq!(
                        CachingSyntectHighlighter.highlight(code, language, theme),
                        SyntectHighlighter.highlight(code, language, theme),
                        "theme {theme}, language {language:?}"
                    );
                }
            }
        }
        for code in ["", "a", "a\n", "a\nb", "a\n\nb\n", "\n"] {
            assert_eq!(
                CachingSyntectHighlighter.highlight(code, Some("python"), DEFAULT_THEME),
                SyntectHighlighter.highlight(code, Some("python"), DEFAULT_THEME),
                "{code:?}"
            );
        }
    }

    #[test]
    fn cached_parsing_preserves_output_after_entry_limit_and_large_lines() {
        let syntaxes = syntax_set();
        let theme = &theme_set().themes[DEFAULT_THEME];
        let syntax = syntaxes.find_syntax_by_token("rust").unwrap();
        let mut code = String::from("let initialize = 0;\n");
        for index in 0..100 {
            code.push_str(&format!("let value_{index} = {index};\n"));
        }
        code.push_str(&format!("// {}\n", "x".repeat(8192)));
        code.push_str("let value_0 = 0;\nlet value_0 = 0;");
        let mut cached = CachedHighlighter::new(syntax, theme);
        let mut direct = HighlightLines::new(syntax, theme);
        for line in LinesWithEndings::from(&code) {
            assert_eq!(
                cached.highlight_line(line, syntaxes).unwrap(),
                direct.highlight_line(line, syntaxes).unwrap()
            );
        }
        assert_eq!(cached.cache.len(), 64);
    }

    #[test]
    fn large_heredoc_capture_never_enters_the_cache() {
        let syntaxes = syntax_set();
        let syntax = syntaxes.find_syntax_by_token("ruby").unwrap();
        let theme = &theme_set().themes[DEFAULT_THEME];
        for prefix in ["", "value = 1\n"] {
            let mut code = format!("{prefix}value = <<END; # {}\n", "x".repeat(16 * 1024));
            for index in 0..80 {
                code.push_str(&format!("body {index}\n"));
            }
            let mut cached = CachedHighlighter::new(syntax, theme);
            let mut direct = HighlightLines::new(syntax, theme);
            for (index, line) in LinesWithEndings::from(&code).enumerate() {
                assert_eq!(
                    cached.highlight_line(line, syntaxes).unwrap(),
                    direct.highlight_line(line, syntaxes).unwrap()
                );
                if prefix.is_empty() {
                    assert!(
                        cached.reference_state.is_none(),
                        "oversized first line must disable snapshots"
                    );
                } else if index > 0 {
                    assert_ne!(
                        cached.reference_state.as_ref(),
                        Some(&cached.parse_state),
                        "fixture must enter captured heredoc state"
                    );
                }
                assert!(
                    cached.cache.is_empty(),
                    "captured opener/body must not enter cache"
                );
            }
            for line in ["END\n", "value = 1\n", "value = 1\n"] {
                assert_eq!(
                    cached.highlight_line(line, syntaxes).unwrap(),
                    direct.highlight_line(line, syntaxes).unwrap()
                );
            }
        }
    }
}

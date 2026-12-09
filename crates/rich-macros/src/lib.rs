//! Compile-time checked markup and derive macros for the `rich` Rust port.
//!
//! **Guide:** [the guide's macros
//! page](https://buchochelliq-labs.github.io/rs-rich-cli/guide/ext/macros/) on
//! the rs-rich site shows it in use; these pages are the API reference.
//!
//! Markup and styles are checked with the core's own parsers, so a literal the
//! macros accept is one the runtime accepts, with one deliberate addition: the
//! macros also reject unknown style names and unclosed tags, which the runtime
//! renders silently as no-ops.
//!
//! | macro | expands to |
//! |---|---|
//! | [`richf!`] | a `rich::Text` from markup with `format!` placeholders |
//! | [`markup!`] | the checked markup literal, a `&'static str` |
//! | [`style!`] | a `rich::Style` |
//! | [`theme_key!`] | the checked theme key, a `&'static str` |
//! | [`derive(RichRecord)`](derive@RichRecord) | `rich_ext::derive::RichRecord` and `rich::Renderable` impls |
//! | [`derive(Inspectable)`](derive@Inspectable) | a `rich_ext::inspect::Inspectable` impl |
//! | [`#[inspect]`](macro@inspect) | the `impl` block, and a `rich_ext::inspect::InspectMethods` impl |
//!
//! # Two ways in
//!
//! The expansions name rs-rich-ext, which holds the runtime they need
//! (`rich_ext::derive`, `rich_ext::inspect` and `rich_ext::__private`), so a
//! crate using the macros depends on rs-rich-ext either way:
//!
//! - **Through rs-rich-ext** (the usual way): turn on its `macros` feature,
//!   which re-exports every macro here at its root (`rich_ext::richf!`,
//!   `#[derive(rich_ext::RichRecord)]`) along with its print macros.
//!
//!   ```toml
//!   rs-rich-ext = { version = "0.1", features = ["macros"] }
//!   ```
//!
//! - **Directly**: depend on rs-rich-macros as well as rs-rich-ext (whose
//!   `macros` feature is then not needed) and name the macros here
//!   (`rich_macros::richf!`). Every example on this page works this way.
//!
//!   ```toml
//!   rs-rich-ext = "0.1"
//!   rs-rich-macros = "0.1"
//!   ```
//!
//! On either route the expansions find rs-rich-ext under the name the
//! calling crate's `Cargo.toml` gives it, so a renamed dependency
//! (`ext = { package = "rs-rich-ext", … }`) works. When it cannot be found
//! there (a crate that reaches the macros through another crate that
//! re-exports them), they name `::rich_ext`.
//!
//! rs-rich-ext requires the exact rs-rich-macros version it was released
//! with (`=X.Y.Z`): an expansion may name an item that only the matching
//! rs-rich-ext has. Use the rs-rich-macros version your rs-rich-ext
//! selects.
//!
//! # Stability
//!
//! What is promised, under SemVer:
//!
//! - **The grammar.** Parsing is strict: every option set is closed, and
//!   anything unknown is a compile error. A new option or input form is a
//!   minor release; making accepted input an error is a major one (with the
//!   exception below). Everything before the template literal in
//!   [`richf!`] and [`markup!`] is reserved for options of the form
//!   `name[...],` or `name = value,`, so options can be added there.
//! - **What the expansion is**: the type and behaviour of the result, and the
//!   public rs-rich-ext items it is built from (`derive::Field`'s
//!   constructor and setters, `derive::Presentation`, the traits it
//!   implements, and `inspect`'s builders, which it calls in `const` items,
//!   so their `const fn` is part of the promise).
//! - **The names** of the seven macros and their helper attributes.
//!
//! What is not:
//!
//! - **The expanded code itself.** It reaches core through
//!   `rich_ext::__private`, which is doc-hidden plumbing outside SemVer; do
//!   not name it.
//! - **The wording of diagnostics**, as with rustc's own. Whether input is
//!   an error is promised; what the message says is not. The repository's
//!   compile-fail tests pin the wording so that changes are deliberate.
//! - **Checks that follow core.** Styles, markup and theme keys are checked
//!   with the linked rs-rich's own parsers and default theme. If an
//!   upstream sync drops a theme key or style word, an accepted
//!   `theme_key!("…")` or `[key]` tag becomes a compile error: the tag would
//!   now render unstyled. That is core's behaviour change, recorded in its
//!   changelog, not a break of this crate. New style words or theme keys
//!   only widen what is accepted.
//!
//! The crate has no Cargo features: rs-rich-ext's `macros` feature is the
//! switch, and the runtimes the macros expand to are always compiled there,
//! so hand-written `RichRecord` and `Inspectable` impls need no macros.

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]

use proc_macro::TokenStream;

mod derive;
mod diag;
mod inspect;
mod markup;
mod runtime;
mod template;

/// A [`Text`](https://docs.rs/rs-rich/latest/rich/text/struct.Text.html)
/// from checked markup with `format!`-style placeholders.
///
/// ```
/// use rich_macros::richf;
///
/// let name = "[admin]";
/// let items = [1, 2, 3];
/// let text = richf!("[bold]{name}[/] has {count:>3} items", count = items.len());
/// // A value prints as given: its brackets are not markup.
/// assert_eq!(text.plain(), "[admin] has   3 items");
/// ```
///
/// # Grammar
///
/// ```text
/// richf!( [keys["key", …],] "template" [, argument]* [,] )
/// argument := expression | name = expression
/// ```
///
/// - `keys[…]` declares custom theme keys the template's tags may name, on top
///   of the default theme's: `richf!(keys["app.title"], "[app.title]{name}[/]")`.
/// - The template is markup with `format!` placeholders: `{}`, `{0}`,
///   `{name}` (an argument, or a variable captured from scope as `format!`
///   does), each with an optional spec (`{x:>8.2}`, `{x:>width$}`,
///   `{x:.prec$}`, `{x:?}`). `{{` and `}}` are literal braces. A spec's `.*`
///   precision is not supported: name it (`{x:.prec$}`).
/// - Positional arguments come before named ones, and every argument must
///   be used.
///
/// # Checks
///
/// Compile errors: an unbalanced, mismatched or unclosed tag; a tag that is
/// neither a style (`bold red on blue`) nor a default theme key
/// (`repr.number`) nor a declared key; a malformed placeholder (the name
/// must be an identifier); an unused argument.
///
/// Values are escaped, so `[` in user data is never read as markup, and a
/// value cannot reach the template's own tags (a trailing `\` does not escape
/// the next one). A `[` before a placeholder that a `]` in the value could
/// complete as a tag is a compile error. A placeholder inside a tag
/// (`[{color}]`) is inserted as markup instead, and that tag is checked at
/// run time only:
///
/// ```
/// use rich_macros::richf;
///
/// let color = "magenta";
/// assert_eq!(richf!("[{color}]hue[/]").plain(), "hue");
/// ```
#[proc_macro]
pub fn richf(input: TokenStream) -> TokenStream {
    template::richf(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// A markup literal, checked at compile time, as a `&'static str`.
///
/// ```
/// use rich_macros::markup;
///
/// const READY: &str = markup!("[green]ready[/]");
/// let text = rich::Text::from_markup(READY).unwrap();
/// assert_eq!(text.plain(), "ready");
/// assert_eq!(markup!(keys["app.title"], "[app.title]T[/]"), "[app.title]T[/]");
/// ```
///
/// # Grammar
///
/// ```text
/// markup!( [keys["key", …],] "markup" [,] )
/// ```
///
/// The literal is checked as [`richf!`]'s template is, without placeholders:
/// balanced tags, each a style, a default theme key or a key declared in
/// `keys[…]`.
#[proc_macro]
pub fn markup(input: TokenStream) -> TokenStream {
    template::markup(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// A [`Style`](https://docs.rs/rs-rich/latest/rich/style/struct.Style.html)
/// from a style definition checked at compile time.
///
/// ```
/// use rich_macros::style;
///
/// let warning = style!("bold red on white");
/// assert_eq!(warning, rich::Style::parse("bold red on white").unwrap());
/// ```
///
/// # Grammar
///
/// ```text
/// style!( "definition" [,] )
/// ```
///
/// The definition is what `Style::parse` accepts: attributes (`bold`,
/// `not italic`), a colour, `on` a background colour, and `link URL`. A
/// theme key is not a style here: resolve one with the console's theme.
#[proc_macro]
pub fn style(input: TokenStream) -> TokenStream {
    template::style(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// A theme key checked against the default theme, as a `&'static str`.
///
/// ```
/// use rich_macros::theme_key;
///
/// const NUMBER: &str = theme_key!("repr.number");
/// assert_eq!(NUMBER, "repr.number");
/// ```
///
/// # Grammar
///
/// ```text
/// theme_key!( "key" [,] )
/// ```
///
/// An unknown key is a compile error that lists keys of the same group.
#[proc_macro]
pub fn theme_key(input: TokenStream) -> TokenStream {
    template::theme_key(input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Implement `rich_ext::derive::RichRecord` and `rich::Renderable` for a
/// struct or enum: it renders as labelled fields, a titled panel or a
/// one-row table, and `rich_ext::derive::table` lays many out as rows.
///
/// ```
/// use rich_macros::RichRecord;
///
/// #[derive(RichRecord)]
/// #[rich(title = "Server")]
/// struct Server {
///     #[rich(label = "Host", style = "bold cyan")]
///     host: String,
///     #[rich(order = -1)]
///     port: u16,
///     #[rich(skip)]
///     secret: String,
///     #[rich(format = "{:.1}%", justify = right)]
///     load: f64,
/// }
///
/// let server = Server {
///     host: "example.com".into(),
///     port: 8080,
///     secret: "hunter2".into(),
///     load: 12.25,
/// };
/// let console = rich::Console::builder().width(40).build();
/// assert_eq!(
///     console.render_to_string(&server),
///     "Server\nport: 8080       \nHost: example.com\nload: 12.2%      ",
/// );
/// ```
///
/// # Grammar
///
/// On the type, `#[rich(…)]` takes, comma-separated (a trailing comma is
/// fine):
///
/// - `title = "…"`: the title. Without it, a panel uses the type name and
///   other structs have none; on an enum it replaces every variant's name.
/// - `panel`: the label/value grid in a titled panel.
/// - `table`: a one-row table with the labels as headers.
///
/// `panel` and `table` exclude each other; the default is a title line, then
/// the grid.
///
/// On a field, `#[rich(…)]` takes:
///
/// - `skip`: leave the field out.
/// - `label = "…"`: the label, instead of the field's name (or a tuple
///   field's index).
/// - `style = "…"`: the value's style, a style definition (`"bold cyan"`)
///   or a default theme key (`"repr.number"`), checked at compile time.
/// - `display`: format with `Display`, not `Debug`; the default for
///   `String`, `str`, `char` and `Cow` fields.
/// - `format = "…"`: format with this `format!` literal, the field its one
///   argument (`"{:.2}"`); excludes `display`.
/// - `justify = left | center | right`, an identifier or a string: the
///   column's justification in a table.
/// - `order = N`: the sort key (an integer, default the field's position).
///
/// `Debug` values without a style are coloured by `ReprHighlighter`. An
/// enum takes each variant's name as its title. A type parameter used in a
/// field's type is bounded by the trait the field is formatted with
/// (`Debug`, `Display`, or the `format` literal's). Unions and enums
/// without variants are refused.
#[proc_macro_derive(RichRecord, attributes(rich))]
pub fn derive_rich_record(input: TokenStream) -> TokenStream {
    derive::rich(syn::parse_macro_input!(input as syn::DeriveInput))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Implement `rich_ext::inspect::Inspectable` for a struct or enum: what
/// `rich_ext::inspect` reports on it, upstream's `rich.inspect` for Rust
/// values. The type's name and doc comment, each field's name, type as
/// written, doc comment, visibility and value, and an enum's variants are
/// collected at compile time.
///
/// ```
/// use rich_macros::Inspectable;
/// use rich_ext::inspect::Inspectable as _;
///
/// /// A point in the plane.
/// #[derive(Debug, Inspectable)]
/// struct Point {
///     /// Horizontal position.
///     pub x: i32,
///     pub y: f64,
///     #[inspect(skip)]
///     cache: Vec<u8>,
/// }
///
/// let point = Point { x: 1, y: 2.5, cache: Vec::new() };
/// assert_eq!(point.inspect_type().doc, " A point in the plane.");
/// let report = rich::Console::builder()
///     .width(60)
///     .build()
///     .render_to_string(&rich_ext::Inspect::new(&point));
/// assert!(report.contains("x = 1 Horizontal position."), "{report}");
/// ```
///
/// # Grammar
///
/// On a field, `#[inspect(…)]` takes one of:
///
/// - `skip`: leave the field out; the value reads `Name { a: 1, .. }`.
/// - `with = path`: format the value with `path`, a function with
///   `Debug::fmt`'s signature.
/// - `nested`: a nested report of a field that is itself `Inspectable`, or
///   an `Option` of one.
///
/// On the type, `#[inspect(methods)]` lists the methods recorded by
/// [`macro@inspect`] on the type's inherent `impl` block.
///
/// Field values are their `Debug` output, so every field's type must
/// implement `Debug` unless it is marked. A type parameter used in a field's
/// type gets a `Debug` bound on that type (`InspectField` for a nested
/// field). Unions and enums without variants are refused.
#[proc_macro_derive(Inspectable, attributes(inspect))]
pub fn derive_inspectable(input: TokenStream) -> TokenStream {
    inspect::derive(syn::parse_macro_input!(input as syn::DeriveInput))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Record an inherent `impl` block's methods for `rich_ext::inspect`: each
/// `fn`'s name, signature as written, doc comment, and whether it is `pub`
/// or `async`. The block itself is unchanged.
///
/// ```
/// use rich_macros::{Inspectable, inspect};
/// use rich_ext::inspect::Inspectable as _;
///
/// #[derive(Debug, Inspectable)]
/// #[inspect(methods)]
/// struct Counter {
///     pub count: u32,
/// }
///
/// #[inspect]
/// impl Counter {
///     /// Count one more.
///     pub fn bump(&mut self) {
///         self.count += 1;
///     }
///
///     #[inspect(skip)]
///     fn internal(&self) {}
/// }
///
/// let methods = Counter { count: 0 }.inspect_methods();
/// assert_eq!(methods.len(), 1);
/// assert_eq!(methods[0].signature, "(&mut self)");
/// ```
///
/// # Grammar
///
/// `#[inspect]` takes no arguments, and goes on an inherent `impl` block
/// (one per type: a second would be a second `InspectMethods` impl). On a
/// method, `#[inspect(skip)]` leaves it out. Mark the type
/// `#[inspect(methods)]` to list them in its report.
#[proc_macro_attribute]
pub fn inspect(args: TokenStream, item: TokenStream) -> TokenStream {
    inspect::methods(args.into(), syn::parse_macro_input!(item as syn::ItemImpl))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

//! Where the expansions find rs-rich-ext, the runtime they name (#951 item 4).
//!
//! A proc macro has no `$crate`, so the crate is looked up in the calling
//! package's `Cargo.toml` with `proc-macro-crate`: a renamed dependency
//! (`ext = { package = "rs-rich-ext", … }`) works. Every path an expansion
//! names in rs-rich-ext goes through [`ext`].

use proc_macro_crate::{FoundCrate, crate_name};
use proc_macro2::{Span, TokenStream};
use quote::quote;

/// The package the expansions name.
const PACKAGE: &str = "rs-rich-ext";

/// Its library name, the name it has when not renamed.
const LIBRARY: &str = "rich_ext";

/// The path to rs-rich-ext from the caller: `::rich_ext`, or `::name` for a
/// dependency renamed to `name`.
pub fn ext() -> TokenStream {
    path(crate_name(PACKAGE).ok())
}

/// [`ext`] for a lookup's result.
///
/// - Not found (the manifest cannot be read, or the caller reaches the
///   macros through another crate): `::rich_ext`.
/// - Found under the package's own name (`rs-rich-ext = "…"`):
///   `proc-macro-crate` reports the package name with `_` for `-`, but Cargo
///   names the crate after its library, so `::rich_ext`.
/// - Rs-rich-ext itself (its examples and doctests; its integration tests
///   come back as the package name): `::rich_ext`, which its library also
///   declares for itself with `extern crate self as rich_ext`. `crate` would
///   be wrong everywhere but the library.
/// - Renamed: `::name`.
fn path(found: Option<FoundCrate>) -> TokenStream {
    let name = match found {
        Some(FoundCrate::Name(name)) if name != PACKAGE.replace('-', "_") => name,
        _ => LIBRARY.to_string(),
    };
    let ident = syn::Ident::new(&name, Span::call_site());
    quote!(::#ident)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_lookup_has_a_path() {
        let cases = [
            (None, "::rich_ext"),
            (Some(FoundCrate::Itself), "::rich_ext"),
            (Some(FoundCrate::Name("rs_rich_ext".into())), "::rich_ext"),
            (Some(FoundCrate::Name("rich_ext".into())), "::rich_ext"),
            (Some(FoundCrate::Name("ext".into())), "::ext"),
        ];
        for (found, expected) in cases {
            assert_eq!(path(found).to_string().replace(' ', ""), expected);
        }
    }
}

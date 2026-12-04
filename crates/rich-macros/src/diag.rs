//! Diagnostics and hygiene shared by the macros (#951 items 10 and 11).

use proc_macro2::{Ident, Span};
use syn::Token;
use syn::meta::ParseNestedMeta;

/// Errors collected over a whole input and reported together, so one build
/// shows every bad option rather than the first.
#[derive(Default)]
pub struct Errors(Option<syn::Error>);

impl Errors {
    pub fn push(&mut self, error: syn::Error) {
        match &mut self.0 {
            Some(errors) => errors.combine(error),
            None => self.0 = Some(error),
        }
    }

    /// The value, or `None` with its error kept.
    pub fn take<T>(&mut self, result: syn::Result<T>) -> Option<T> {
        result.map_err(|error| self.push(error)).ok()
    }

    pub fn finish(self) -> syn::Result<()> {
        self.0.map_or(Ok(()), Err)
    }
}

/// Record `error` for an option that was not understood, and consume its
/// `= value` or `(…)` so parsing goes on to the next option.
pub fn unknown(
    meta: &ParseNestedMeta<'_>,
    errors: &mut Errors,
    error: syn::Error,
) -> syn::Result<()> {
    errors.push(error);
    if meta.input.peek(Token![=]) {
        meta.value()?.parse::<syn::Expr>()?;
    } else if meta.input.peek(syn::token::Paren) {
        let _content;
        syn::parenthesized!(_content in meta.input);
    }
    Ok(())
}

/// A local of the generated code. `mixed_site` resolves it at the macro, so
/// a user's variable of the same name is neither shadowed nor captured.
pub fn local(name: &str) -> Ident {
    Ident::new(name, Span::mixed_site())
}

//! `#[derive(RichRecord)]`: a `RichRecord` and a `Renderable` impl.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote};
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Fields, LitInt, LitStr};

use crate::diag::{Errors, local, unknown};

#[derive(Default)]
struct TypeOptions {
    title: Option<LitStr>,
    panel: bool,
    table: bool,
    /// Where `panel` and `table` were written, for the error on both.
    presentation: Vec<proc_macro2::Span>,
}

struct FieldOptions {
    skip: bool,
    label: Option<LitStr>,
    style: Option<LitStr>,
    display: bool,
    format: Option<LitStr>,
    /// `left`, `center` or `right`, as an identifier or a string.
    justify: Option<String>,
    order: i64,
}

fn type_options(input: &DeriveInput, errors: &mut Errors) -> TypeOptions {
    let mut options = TypeOptions::default();
    for attr in input.attrs.iter().filter(|a| a.path().is_ident("rich")) {
        let parsed = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("title") {
                options.title = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("panel") {
                options.panel = true;
                options.presentation.push(meta.path.span());
            } else if meta.path.is_ident("table") {
                options.table = true;
                options.presentation.push(meta.path.span());
            } else {
                let error = meta.error("expected `title = \"…\"`, `panel` or `table`");
                return unknown(&meta, errors, error);
            }
            Ok(())
        });
        errors.take(parsed);
    }
    if options.panel && options.table {
        // At the second of the two.
        let span = options.presentation.last().copied();
        errors.push(syn::Error::new(
            span.unwrap_or_else(|| input.ident.span()),
            "choose one of `panel` and `table`",
        ));
    }
    options
}

fn field_options(field: &syn::Field, errors: &mut Errors) -> FieldOptions {
    let mut options = FieldOptions {
        skip: false,
        label: None,
        style: None,
        display: false,
        format: None,
        justify: None,
        order: 0,
    };
    for attr in field.attrs.iter().filter(|a| a.path().is_ident("rich")) {
        let parsed = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("skip") {
                options.skip = true;
            } else if meta.path.is_ident("display") {
                options.display = true;
            } else if meta.path.is_ident("label") {
                options.label = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("style") {
                // A style definition or a default theme key, as a tag in
                // `richf!` may be (#951 item 3).
                let style: LitStr = meta.value()?.parse()?;
                if crate::markup::known_style(&style.value(), &[]) {
                    options.style = Some(style);
                } else {
                    let error = rich::Style::parse(&style.value())
                        .err()
                        .map_or_else(String::new, |error| format!(": {error}"));
                    errors.push(syn::Error::new(
                        style.span(),
                        format!(
                            "invalid style{error}; expected a style such as `bold red` \
                             or a default theme key such as `repr.number`"
                        ),
                    ));
                }
            } else if meta.path.is_ident("format") {
                options.format = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("justify") {
                // `justify = right`, or the string form `justify = "right"`.
                let value = meta.value()?;
                let (justify, span) = if value.peek(LitStr) {
                    let justify: LitStr = value.parse()?;
                    (justify.value(), justify.span())
                } else {
                    let justify: syn::Ident = value.parse()?;
                    (justify.to_string(), justify.span())
                };
                if matches!(justify.as_str(), "left" | "center" | "right") {
                    options.justify = Some(justify);
                } else {
                    errors.push(syn::Error::new(
                        span,
                        "expected `left`, `center` or `right`",
                    ));
                }
            } else if meta.path.is_ident("order") {
                let order: LitInt = meta.value()?.parse()?;
                options.order = order.base10_parse()?;
            } else {
                let error = meta.error(
                    "expected `skip`, `label`, `style`, `display`, `format`, `justify` or `order`",
                );
                return unknown(&meta, errors, error);
            }
            Ok(())
        });
        errors.take(parsed);
    }
    if let (true, Some(format)) = (options.display, &options.format) {
        errors.push(syn::Error::new(
            format.span(),
            "use either `display` or `format`",
        ));
    }
    options
}

/// Text-like types (`String`, `str`, `char`, `Cow<str>`, and references to
/// them) show with `Display`, unquoted; everything else with `Debug`.
fn is_text(ty: &syn::Type) -> bool {
    match ty {
        syn::Type::Reference(reference) => is_text(&reference.elem),
        syn::Type::Path(path) => path.path.segments.last().is_some_and(|segment| {
            matches!(
                segment.ident.to_string().as_str(),
                "String" | "str" | "char" | "Cow"
            )
        }),
        _ => false,
    }
}

/// The formatting traits a `format = "…"` literal asks of its argument, by
/// each placeholder's type character (`{:.2}` is `Display`, `{:x}`
/// `LowerHex`, `{:#x?}` `Debug`).
fn format_traits(format: &str) -> Vec<&'static str> {
    let mut traits = Vec::new();
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '{' {
            continue;
        }
        if chars.peek() == Some(&'{') {
            chars.next();
            continue;
        }
        let inner: String = chars.by_ref().take_while(|c| *c != '}').collect();
        let spec = inner.split_once(':').map_or("", |(_, spec)| spec);
        let name = match spec.chars().last() {
            Some('?') => "Debug",
            Some('x') => "LowerHex",
            Some('X') => "UpperHex",
            Some('o') => "Octal",
            Some('b') => "Binary",
            Some('e') => "LowerExp",
            Some('E') => "UpperExp",
            Some('p') => "Pointer",
            _ => "Display",
        };
        if !traits.contains(&name) {
            traits.push(name);
        }
    }
    traits
}

/// The pattern binding a variant's or struct's fields, and the `Field`
/// expressions built from the bindings. A field whose type names one of the
/// type parameters adds a bound on that type for the trait its value is
/// formatted with (#951 item 17), as `derive(Inspectable)` does.
fn fields(
    ext: &TokenStream,
    fields: &Fields,
    params: &[String],
    predicates: &mut Vec<TokenStream>,
    errors: &mut Errors,
) -> (TokenStream, Vec<TokenStream>) {
    let mut entries: Vec<(i64, usize, TokenStream)> = Vec::new();
    let mut pattern = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let options = field_options(field, errors);
        let binding = local(&format!("__rich_field{index}"));
        match &field.ident {
            Some(ident) => pattern.push(quote!(#ident: #binding)),
            None => pattern.push(quote!(#binding)),
        }
        if options.skip {
            continue;
        }
        let label = match (&options.label, &field.ident) {
            (Some(label), _) => label.value(),
            (None, Some(ident)) => ident.to_string().trim_start_matches("r#").to_string(),
            (None, None) => index.to_string(),
        };
        let display = options.display || is_text(&field.ty);
        let format = match (&options.format, display) {
            (Some(format), _) => quote!(#format),
            (None, true) => quote!("{}"),
            (None, false) => quote!("{:?}"),
        };
        let ty = &field.ty;
        if crate::inspect::mentions(ty.to_token_stream(), params) {
            let traits = match &options.format {
                Some(format) => format_traits(&format.value()),
                None if display => vec!["Display"],
                None => vec!["Debug"],
            };
            for name in traits {
                let name = syn::Ident::new(name, proc_macro2::Span::call_site());
                predicates.push(quote!(#ty: ::std::fmt::#name));
            }
        }
        // `Field`'s constructor and setters, not a struct literal: it is
        // `#[non_exhaustive]` (#951 item 5).
        let mut entry =
            quote!(#ext::derive::Field::new(#label, ::std::format!(#format, *#binding)));
        if let Some(style) = &options.style {
            // A theme key stays a name, resolved by the console's theme as a
            // markup tag is; a style definition is parsed as before.
            // The key is checked trimmed, so it is emitted trimmed: the
            // theme lookup is exact.
            let value = style.value();
            let trimmed = value.trim();
            let key = rich::theme::DEFAULT_STYLES
                .iter()
                .any(|(name, _)| *name == trimmed);
            entry = if key {
                quote!(#entry.style(#trimmed))
            } else {
                quote!(#entry.style(
                    #ext::__private::rich::Style::parse(#style).expect("style checked by derive(RichRecord)")
                ))
            };
        }
        match options.justify.as_deref() {
            Some("center") => {
                entry = quote!(#entry.justify(#ext::__private::rich::Justify::Center))
            }
            Some("right") => entry = quote!(#entry.justify(#ext::__private::rich::Justify::Right)),
            _ => {}
        }
        let highlight = options.format.is_none() && !display && options.style.is_none();
        if !highlight {
            entry = quote!(#entry.highlight(false));
        }
        entries.push((options.order, index, entry));
    }
    entries.sort_by_key(|(order, index, _)| (*order, *index));
    let pattern = match fields {
        Fields::Named(_) => quote!({ #(#pattern,)* }),
        Fields::Unnamed(_) => quote!(( #(#pattern,)* )),
        Fields::Unit => quote!(),
    };
    (
        pattern,
        entries.into_iter().map(|(_, _, entry)| entry).collect(),
    )
}

pub fn rich(input: DeriveInput) -> syn::Result<TokenStream> {
    let mut errors = Errors::default();
    let options = type_options(&input, &mut errors);
    let ext = crate::runtime::ext();
    let name = &input.ident;
    let params: Vec<String> = input
        .generics
        .type_params()
        .map(|param| param.ident.to_string())
        .collect();
    let mut predicates = Vec::new();
    let presentation = if options.panel {
        quote!(#ext::derive::Presentation::Panel)
    } else if options.table {
        quote!(#ext::derive::Presentation::Table)
    } else {
        quote!(#ext::derive::Presentation::Fields)
    };
    let title_override = options.title.as_ref().map(LitStr::value);

    let arms = match &input.data {
        Data::Struct(data) => {
            let (pattern, entries) =
                fields(&ext, &data.fields, &params, &mut predicates, &mut errors);
            let title = match &title_override {
                Some(title) => {
                    quote!(::std::option::Option::Some(::std::string::String::from(#title)))
                }
                None if options.panel => {
                    let name = name.to_string();
                    quote!(::std::option::Option::Some(::std::string::String::from(#name)))
                }
                None => quote!(::std::option::Option::None),
            };
            vec![quote!(Self #pattern => (#title, ::std::vec![#(#entries),*]))]
        }
        Data::Enum(data) => {
            let mut arms = Vec::new();
            for variant in &data.variants {
                let ident = &variant.ident;
                let (pattern, entries) =
                    fields(&ext, &variant.fields, &params, &mut predicates, &mut errors);
                let title = title_override.clone().unwrap_or_else(|| ident.to_string());
                arms.push(quote!(Self::#ident #pattern => (
                    ::std::option::Option::Some(::std::string::String::from(#title)),
                    ::std::vec![#(#entries),*]
                )));
            }
            if arms.is_empty() {
                errors.push(syn::Error::new(
                    name.span(),
                    "cannot derive RichRecord for an empty enum",
                ));
            }
            arms
        }
        Data::Union(_) => {
            errors.push(syn::Error::new(
                name.span(),
                "cannot derive RichRecord for a union",
            ));
            Vec::new()
        }
    };
    errors.finish()?;
    let mut generics = input.generics.clone();
    if !predicates.is_empty() {
        let where_clause = generics.make_where_clause();
        for predicate in predicates {
            where_clause.predicates.push(syn::parse2(predicate)?);
        }
    }
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    // `Renderable` is `Send + Sync`: a generic type renders where its
    // parameters let it be both (a concrete one is checked by the compiler).
    let mut render_generics = generics.clone();
    if render_generics.type_params().next().is_some() {
        render_generics
            .make_where_clause()
            .predicates
            .push(syn::parse_quote!(Self: ::std::marker::Send + ::std::marker::Sync));
    }
    let render_where = render_generics.split_for_impl().2;

    Ok(quote! {
        #[automatically_derived]
        impl #impl_generics #ext::derive::RichRecord for #name #ty_generics #where_clause {
            #[allow(unused_variables)]
            fn rich_record(&self) -> (
                ::std::option::Option<::std::string::String>,
                ::std::vec::Vec<#ext::derive::Field>,
            ) {
                match self {
                    #(#arms,)*
                }
            }

            fn rich_presentation(&self) -> #ext::derive::Presentation {
                #presentation
            }
        }

        #[automatically_derived]
        impl #impl_generics #ext::__private::rich::Renderable for #name #ty_generics #render_where {
            fn rich_render(
                &self,
                console: &#ext::__private::rich::Console,
                options: &#ext::__private::rich::ConsoleOptions,
            ) -> ::std::vec::Vec<#ext::__private::rich::Segment> {
                #ext::derive::render(self, console, options)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::format_traits;

    #[test]
    fn format_literals_name_their_traits() {
        assert_eq!(format_traits("{:.1}%"), ["Display"]);
        assert_eq!(format_traits("{:?} {{x}} {:#x?}"), ["Debug"]);
        assert_eq!(format_traits("{:08x}/{0:e}"), ["LowerHex", "LowerExp"]);
        assert_eq!(format_traits("{{}}"), Vec::<&str>::new());
    }
}

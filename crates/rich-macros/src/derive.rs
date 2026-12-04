//! `#[derive(RichRecord)]`: a `RichRecord` and a `Renderable` impl.

use proc_macro2::TokenStream;
use quote::quote;
use syn::spanned::Spanned;
use syn::{Data, DeriveInput, Fields, LitInt, LitStr};

use crate::diag::{Errors, local, unknown};

#[derive(Default)]
struct TypeOptions {
    title: Option<LitStr>,
    panel: bool,
    table: bool,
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
            } else if meta.path.is_ident("table") {
                options.table = true;
            } else {
                let error = meta.error("expected `title = \"…\"`, `panel` or `table`");
                return unknown(&meta, errors, error);
            }
            Ok(())
        });
        errors.take(parsed);
    }
    if options.panel && options.table {
        errors.push(syn::Error::new(
            input.ident.span(),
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
    if options.display && options.format.is_some() {
        errors.push(syn::Error::new(
            field.span(),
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

/// The pattern binding a variant's or struct's fields, and the `Field`
/// expressions built from the bindings.
fn fields(
    ext: &TokenStream,
    fields: &Fields,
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
        // `Field`'s constructor and setters, not a struct literal: it is
        // `#[non_exhaustive]` (#951 item 5).
        let mut entry = quote!(#ext::derive::Field::new(#label, ::std::format!(#format, #binding)));
        if let Some(style) = &options.style {
            // A theme key stays a name, resolved by the console's theme as a
            // markup tag is; a style definition is parsed as before.
            let key = rich::theme::DEFAULT_STYLES
                .iter()
                .any(|(name, _)| *name == style.value().trim());
            entry = if key {
                quote!(#entry.style(#style))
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
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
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
            let (pattern, entries) = fields(&ext, &data.fields, &mut errors);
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
                let (pattern, entries) = fields(&ext, &variant.fields, &mut errors);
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
        impl #impl_generics #ext::__private::rich::Renderable for #name #ty_generics #where_clause {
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

//! `#[verifies(...)]`: links a test to the OpenSpec requirements or scenarios
//! it verifies, checked at compile time.
//!
//! ```ignore
//! use spec_link::verifies;
//!
//! #[verifies("strike-clustering/transitive-overlap-merges-into-one-cluster")]
//! #[test]
//! fn merge_overlapping_is_transitive() { /* ... */ }
//! ```
//!
//! IDs are `<capability>/<slug>` (see `spec_model::slugify`).  At expansion
//! time the attribute
//!
//! - loads the `openspec` directory (the `SPEC_LINK_OPENSPEC_DIR` environment
//!   variable, or the closest `openspec/` above `CARGO_MANIFEST_DIR`),
//! - reports every unknown ID as a compile error with suggestions,
//! - appends the linked scenario text to the function's rustdoc, so it shows
//!   up on hover in the editor,
//! - inserts an `include_bytes!` of every spec file it read into the function
//!   body.  That registers the specs as build inputs, so editing a spec
//!   recompiles and re-checks the tests linking to it.  (Changes to
//!   `SPEC_LINK_OPENSPEC_DIR` itself are not tracked.)
//!
//! Spec files are re-read on every expansion on purpose: rust-analyzer keeps
//! proc macros loaded for a long time, and a cache would go stale.

use proc_macro::TokenStream;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{parse_macro_input, parse_quote, ItemFn, LitStr, Token};

use spec_model::{find_openspec_dir, SpecIndex};

#[proc_macro_attribute]
pub fn verifies(args: TokenStream, item: TokenStream) -> TokenStream {
    let ids = parse_macro_input!(args with Punctuated::<LitStr, Token![,]>::parse_terminated);
    let mut function = parse_macro_input!(item as ItemFn);

    match link(&ids, &mut function) {
        Ok(()) => quote!(#function).into(),
        // Keep the original function so one bad ID does not cascade into
        // "cannot find function" errors elsewhere.
        Err(error) => {
            let error = error.to_compile_error();
            quote!(#error #function).into()
        }
    }
}

fn link(ids: &Punctuated<LitStr, Token![,]>, function: &mut ItemFn) -> syn::Result<()> {
    if ids.is_empty() {
        return Err(syn::Error::new(
            proc_macro2::Span::call_site(),
            "expected at least one spec id, e.g. #[verifies(\"capability/scenario-slug\")]",
        ));
    }
    let index = load_index()?;

    let mut docs = Vec::new();
    let mut errors: Option<syn::Error> = None;
    for id in ids {
        match index.resolve(&id.value()) {
            Ok(entry) => docs.push(entry.doc_text()),
            Err(err) => {
                let err = syn::Error::new(id.span(), err);
                match errors.as_mut() {
                    Some(errors) => errors.combine(err),
                    None => errors = Some(err),
                }
            }
        }
    }
    if let Some(errors) = errors {
        return Err(errors);
    }

    if function
        .attrs
        .iter()
        .any(|attr| attr.path().is_ident("doc"))
    {
        function.attrs.push(parse_quote!(#[doc = ""]));
    }
    for doc in docs {
        function.attrs.push(parse_quote!(#[doc = #doc]));
    }

    for (position, file) in index.files().iter().enumerate() {
        let path = file.display().to_string();
        function.block.stmts.insert(
            position,
            parse_quote! {
                // Build-input tracking only, see the crate docs.
                const _: &[u8] = ::core::include_bytes!(#path);
            },
        );
    }
    Ok(())
}

fn load_index() -> syn::Result<SpecIndex> {
    let call_site = proc_macro2::Span::call_site();
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| syn::Error::new(call_site, "CARGO_MANIFEST_DIR is not set"))?;
    let openspec = find_openspec_dir(std::path::Path::new(&manifest_dir)).ok_or_else(|| {
        syn::Error::new(
            call_site,
            format!(
                "no `openspec` directory found above {}; set {}",
                std::path::Path::new(&manifest_dir).display(),
                spec_model::OPENSPEC_DIR_ENV
            ),
        )
    })?;
    SpecIndex::load(&openspec).map_err(|err| {
        syn::Error::new(
            call_site,
            format!(
                "cannot read OpenSpec specs in {}: {err}",
                openspec.display()
            ),
        )
    })
}

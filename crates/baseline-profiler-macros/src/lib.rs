#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as Tokens};
use quote::{quote, quote_spanned};
use std::path::{Component, Path, PathBuf};
use syn::ext::IdentExt;
use syn::{
    Attribute, Block, Ident, Item, LitStr, Signature,
    visit_mut::{self, VisitMut},
};

fn is_profile(attr: &Attribute) -> bool {
    let parts: Vec<_> = attr
        .path()
        .segments
        .iter()
        .map(|part| part.ident.to_string())
        .collect();
    parts == ["profile"] || parts == ["baseline_profiler_macros", "profile"]
}

fn skip(attrs: &mut Vec<Attribute>) -> syn::Result<bool> {
    let mut skipped = false;
    let mut error = None;
    attrs.retain(|a| {
        if !is_profile(a) {
            return true;
        }
        match &a.meta {
            syn::Meta::Path(_) => (),
            syn::Meta::List(_) => match a.parse_args::<Ident>() {
                Ok(arg) if arg == "skip" => skipped = true,
                _ => {
                    error = Some(syn::Error::new_spanned(
                        a,
                        "expected #[profile] or #[profile(skip)]",
                    ))
                }
            },
            _ => {
                error = Some(syn::Error::new_spanned(
                    a,
                    "expected #[profile] or #[profile(skip)]",
                ))
            }
        }
        false
    });
    if let Some(e) = error {
        Err(e)
    } else {
        Ok(skipped)
    }
}

struct Instrument {
    file: Option<LitStr>,
    error: Option<syn::Error>,
}

impl Instrument {
    fn skipped(&mut self, attrs: &mut Vec<Attribute>) -> bool {
        match skip(attrs) {
            Ok(value) => value,
            Err(error) => {
                self.error = Some(error);
                true
            }
        }
    }

    fn wrap(&self, sig: &Signature, block: &mut Block) {
        if sig.constness.is_some() {
            return;
        }
        let ident = &sig.ident;
        let span = ident.span();
        let location = match &self.file {
            Some(file) => {
                let line = span.start().line as u32;
                quote!(#file, #line)
            }
            None => quote_spanned!(span=> file!(), line!()),
        };
        let name = quote_spanned!(span=> concat!(module_path!(), "::", stringify!(#ident)));
        if sig.asyncness.is_some() {
            let original = std::mem::replace(block, syn::parse_quote!({}));
            *block = syn::parse_quote!({
                ::baseline_profiler::__private::instrument(#name, #location, async move #original).await
            });
        } else {
            // Borrowing extends the guard to block exit without introducing a
            // binding that can shadow an argument after file tokens are reparsed.
            let stmt = syn::parse_quote!(let _ = &::baseline_profiler::__private::enter(#name, #location););
            block.stmts.insert(0, stmt);
        }
    }
}

impl VisitMut for Instrument {
    fn visit_item_fn_mut(&mut self, function: &mut syn::ItemFn) {
        if self.skipped(&mut function.attrs) {
            return;
        }
        visit_mut::visit_item_fn_mut(self, function);
        self.wrap(&function.sig, &mut function.block);
    }
    fn visit_impl_item_fn_mut(&mut self, function: &mut syn::ImplItemFn) {
        if self.skipped(&mut function.attrs) {
            return;
        }
        visit_mut::visit_impl_item_fn_mut(self, function);
        self.wrap(&function.sig, &mut function.block);
    }
    fn visit_trait_item_fn_mut(&mut self, function: &mut syn::TraitItemFn) {
        if self.skipped(&mut function.attrs) {
            return;
        }
        visit_mut::visit_trait_item_fn_mut(self, function);
        if let Some(body) = &mut function.default {
            self.wrap(&function.sig, body);
        }
    }
    fn visit_item_mod_mut(&mut self, module: &mut syn::ItemMod) {
        if self.skipped(&mut module.attrs) {
            return;
        }
        if module.content.is_none() {
            self.error = Some(syn::Error::new_spanned(
                module,
                "an out-of-line module requires profile_file! to instrument its source",
            ));
            return;
        }
        visit_mut::visit_item_mod_mut(self, module);
    }
    fn visit_item_impl_mut(&mut self, item: &mut syn::ItemImpl) {
        if self.skipped(&mut item.attrs) {
            return;
        }
        visit_mut::visit_item_impl_mut(self, item);
    }
    fn visit_item_trait_mut(&mut self, item: &mut syn::ItemTrait) {
        if self.skipped(&mut item.attrs) {
            return;
        }
        visit_mut::visit_item_trait_mut(self, item);
    }
}

fn expand(args: Tokens, input: Tokens) -> syn::Result<Tokens> {
    if !args.is_empty() {
        let arg: Ident = syn::parse2(args)?;
        if arg == "skip" {
            return Ok(input);
        }
        return Err(syn::Error::new_spanned(arg, "expected no argument or skip"));
    }
    let mut item: Item = syn::parse2(input)?;
    if !matches!(
        item,
        Item::Fn(_) | Item::Mod(_) | Item::Impl(_) | Item::Trait(_)
    ) {
        return Err(syn::Error::new_spanned(
            item,
            "profile expects a function, inline module, impl or trait",
        ));
    }
    if matches!(&item, Item::Mod(m) if m.content.is_none()) {
        return Err(syn::Error::new_spanned(
            item,
            "use profile_file! inside this module to instrument a separate source file",
        ));
    }
    let mut instrument = Instrument {
        file: None,
        error: None,
    };
    instrument.visit_item_mut(&mut item);
    if let Some(error) = instrument.error {
        return Err(error);
    }
    Ok(quote!(#item))
}

/// Instrument functions in an item while preserving their return values.
#[proc_macro_attribute]
pub fn profile(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args.into(), input.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn simple_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

struct SourceSafety {
    error: Option<syn::Error>,
}
impl VisitMut for SourceSafety {
    fn visit_macro_mut(&mut self, mac: &mut syn::Macro) {
        if mac.path.segments.last().is_some_and(|s| {
            matches!(
                s.ident.to_string().as_str(),
                "file" | "line" | "column" | "include" | "include_str" | "include_bytes"
            )
        }) {
            self.error = Some(syn::Error::new_spanned(
                mac,
                "location-dependent macros require inline #[profile] instrumentation instead of profile_file!",
            ));
            return;
        }
        visit_mut::visit_macro_mut(self, mac);
    }
}

struct FileLoader {
    root: PathBuf,
    active: Vec<PathBuf>,
    inputs: Vec<LitStr>,
}

impl FileLoader {
    fn read(&mut self, relative: &Path, anchor: Span) -> syn::Result<Vec<Item>> {
        if !simple_relative(relative) {
            return Err(syn::Error::new(
                anchor,
                "profile_file requires paths inside the Cargo package without parent components",
            ));
        }
        if self.active.iter().any(|path| path == relative) || self.active.len() >= 64 {
            return Err(syn::Error::new(
                anchor,
                "cyclic or excessively nested module source",
            ));
        }
        let source_path = self.root.join(relative);
        let resolved = source_path.canonicalize().map_err(|error| {
            syn::Error::new(
                anchor,
                format!("cannot resolve {}: {error}", relative.display()),
            )
        })?;
        if !resolved.starts_with(
            self.root
                .canonicalize()
                .map_err(|error| syn::Error::new(anchor, error))?,
        ) {
            return Err(syn::Error::new(
                anchor,
                "module source is outside the package",
            ));
        }
        let text = std::fs::read_to_string(&resolved).map_err(|error| {
            syn::Error::new(
                anchor,
                format!("cannot read {}: {error}", relative.display()),
            )
        })?;
        let mut source = syn::parse_file(&text)?;
        if let Some(attr) = source.attrs.first() {
            return Err(syn::Error::new_spanned(
                attr,
                "move file-level attributes to the enclosing module",
            ));
        }
        let mut safety = SourceSafety { error: None };
        safety.visit_file_mut(&mut source);
        if let Some(error) = safety.error {
            return Err(error);
        }
        self.active.push(relative.to_path_buf());
        let file = LitStr::new(&relative.to_string_lossy().replace('\\', "/"), anchor);
        self.inputs.push(file.clone());
        let parent = relative.parent().unwrap();
        let directory = match relative.file_name().and_then(|s| s.to_str()) {
            Some("main.rs" | "lib.rs" | "mod.rs") => parent.to_path_buf(),
            _ => parent.join(relative.file_stem().unwrap()),
        };
        self.items(&mut source.items, &directory, parent, &file)?;
        self.active.pop();
        Ok(source.items)
    }

    fn items(
        &mut self,
        items: &mut [Item],
        directory: &Path,
        file_parent: &Path,
        file: &LitStr,
    ) -> syn::Result<()> {
        for item in items {
            if let Item::Mod(module) = item {
                if skip(&mut module.attrs)? {
                    return Err(syn::Error::new_spanned(
                        module,
                        "profile_file supports skipped functions; use inline #[profile] to skip a whole module",
                    ));
                }
                let name = module.ident.unraw().to_string();
                let location = module.ident.span();
                if let Some((_, children)) = &mut module.content {
                    self.items(
                        children,
                        &directory.join(&name),
                        &directory.join(&name),
                        file,
                    )?;
                } else {
                    if module
                        .attrs
                        .iter()
                        .any(|a| a.path().is_ident("cfg") || a.path().is_ident("cfg_attr"))
                    {
                        return Err(syn::Error::new_spanned(
                            module,
                            "conditional source modules require separate profile_file! calls inside their inline module bodies",
                        ));
                    }
                    let paths: Vec<_> = module
                        .attrs
                        .iter()
                        .filter(|a| a.path().is_ident("path"))
                        .collect();
                    if paths.len() > 1 {
                        return Err(syn::Error::new_spanned(module, "duplicate module path"));
                    }
                    let target = if let Some(attr) = paths.first() {
                        let syn::Meta::NameValue(value) = &attr.meta else {
                            return Err(syn::Error::new_spanned(
                                attr,
                                "expected #[path = \"file.rs\"]",
                            ));
                        };
                        let syn::Expr::Lit(expr) = &value.value else {
                            return Err(syn::Error::new_spanned(
                                attr,
                                "expected a literal module path",
                            ));
                        };
                        let syn::Lit::Str(path) = &expr.lit else {
                            return Err(syn::Error::new_spanned(
                                attr,
                                "expected a literal module path",
                            ));
                        };
                        if !simple_relative(Path::new(&path.value())) {
                            return Err(syn::Error::new_spanned(
                                path,
                                "module path must remain inside its source directory",
                            ));
                        }
                        file_parent.join(path.value())
                    } else {
                        let flat = directory.join(format!("{name}.rs"));
                        let nested = directory.join(&name).join("mod.rs");
                        match (
                            self.root.join(&flat).is_file(),
                            self.root.join(&nested).is_file(),
                        ) {
                            (true, false) => flat,
                            (false, true) => nested,
                            (true, true) => {
                                return Err(syn::Error::new(
                                    location,
                                    "both module.rs and module/mod.rs exist",
                                ));
                            }
                            _ => {
                                return Err(syn::Error::new(
                                    location,
                                    format!("cannot find module {name}"),
                                ));
                            }
                        }
                    };
                    let children = self.read(&target, location)?;
                    module.attrs.retain(|a| !a.path().is_ident("path"));
                    module.content = Some((syn::token::Brace::default(), children));
                    module.semi = None;
                }
                continue;
            }
            let mut visitor = Instrument {
                file: Some(file.clone()),
                error: None,
            };
            visitor.visit_item_mut(item);
            if let Some(error) = visitor.error {
                return Err(error);
            }
        }
        Ok(())
    }
}

fn expand_file(path: LitStr) -> syn::Result<Tokens> {
    let root = std::env::var_os("CARGO_MANIFEST_DIR")
        .ok_or_else(|| syn::Error::new_spanned(&path, "CARGO_MANIFEST_DIR is unavailable"))?;
    let relative = path.value();
    // Compiler spans for string-parsed source identify the macro invocation.
    // proc_macro2's source parser retains actual file line numbers instead.
    let result = {
        struct SourceSpans;
        impl Drop for SourceSpans {
            fn drop(&mut self) {
                proc_macro2::fallback::unforce();
            }
        }
        proc_macro2::fallback::force();
        let _source_spans = SourceSpans;
        let mut loader = FileLoader {
            root: root.into(),
            active: Vec::new(),
            inputs: Vec::new(),
        };
        loader.read(Path::new(&relative), Span::call_site())
            .map(|items| {
                let inputs = loader.inputs;
                quote! {
                    #(const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", #inputs));)*
                    #(#items)*
                }.to_string()
            }).map_err(|error| error.to_string())
    };
    result
        .map_err(|error| syn::Error::new_spanned(&path, error))?
        .parse()
        .map_err(|error| {
            syn::Error::new_spanned(path, format!("cannot emit instrumented source: {error}"))
        })
}

/// Include and instrument a Rust source file relative to its Cargo package.
#[proc_macro]
pub fn profile_file(input: TokenStream) -> TokenStream {
    syn::parse::<LitStr>(input)
        .and_then(expand_file)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_functions_methods_and_defaults_are_instrumented() {
        let output = expand(
            Tokens::new(),
            quote! {
                mod a {
                    fn f() { fn g() {} g() }
                    impl S { async fn work(&self) -> usize { 1 } }
                    trait T { fn empty(); fn default(&self) {} }
                    const fn const_value() -> usize { 1 }
                    #[profile(skip)] fn skip() {}
                }
            },
        )
        .unwrap()
        .to_string();
        assert_eq!(output.matches("__private :: enter").count(), 3);
        assert_eq!(output.matches("__private :: instrument").count(), 1);
        assert!(!output.contains("profile (skip)"));
    }
    #[test]
    fn invalid_arguments_and_items_are_rejected() {
        assert!(
            expand(
                quote!(unknown),
                quote!(
                    fn f() {}
                )
            )
            .is_err()
        );
        assert!(
            expand(
                Tokens::new(),
                quote!(
                    struct S;
                )
            )
            .is_err()
        );
        assert!(
            expand(
                Tokens::new(),
                quote!(
                    mod out;
                )
            )
            .is_err()
        );
        assert!(
            expand(
                Tokens::new(),
                quote!(
                    mod a {
                        #[profile(no)]
                        fn f() {}
                    }
                )
            )
            .is_err()
        );
        assert_eq!(
            expand(
                quote!(skip),
                quote!(
                    fn f() {}
                )
            )
            .unwrap()
            .to_string(),
            quote!(
                fn f() {}
            )
            .to_string()
        );
    }
}

#[cfg(test)]
mod file_tests {
    use super::*;
    use std::fs;

    #[test]
    fn files_preserve_definition_lines_and_follow_module_layout() {
        let root = std::env::temp_dir().join(format!(
            "prof-macros-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir_all(root.join("src/top/inside")).unwrap();
        fs::write(root.join("src/top.rs"),"mod child;\nmod inside { mod sub; }\n#[path=\"alternative.rs\"] mod alias;\npub fn root() {}\n").unwrap();
        fs::write(root.join("src/top/child.rs"), "\n\npub fn child() {}\n").unwrap();
        fs::write(root.join("src/top/inside/sub.rs"), "pub fn sub() {}\n").unwrap();
        fs::write(root.join("src/alternative.rs"), "pub fn renamed() {}\n").unwrap();
        let mut loader = FileLoader {
            root: root.clone(),
            active: Vec::new(),
            inputs: Vec::new(),
        };
        let items = loader
            .read(Path::new("src/top.rs"), Span::call_site())
            .unwrap();
        let tokens = quote!(#(#items)*).to_string();
        assert_eq!(tokens.matches("__private :: enter").count(), 4);
        assert!(tokens.contains("\"src/top/child.rs\" , 3u32"), "{tokens}");
        assert!(tokens.contains("\"src/top.rs\" , 4u32"));
        assert_eq!(loader.inputs.len(), 4);
        fs::write(
            root.join("src/top.rs"),
            "#[profile(skip)] fn f() { let _=file!(); }",
        )
        .unwrap();
        assert!(
            loader
                .read(Path::new("src/top.rs"), Span::call_site())
                .is_err()
        );
        fs::write(root.join("src/top.rs"), "#[cfg(any())] mod child;").unwrap();
        assert!(
            loader
                .read(Path::new("src/top.rs"), Span::call_site())
                .is_err()
        );
        fs::write(
            root.join("src/top.rs"),
            "#[path=\"../outside.rs\"] mod child;",
        )
        .unwrap();
        assert!(
            loader
                .read(Path::new("src/top.rs"), Span::call_site())
                .is_err()
        );
        fs::remove_dir_all(root).unwrap();
    }
}

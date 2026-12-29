//! A view's look: the theme's tokens (phase 2), each style worked out once
//! (phase 7, before the views), the value a style property takes, on a
//! tag or in a style, and the attributes a `class=` places on an element.
//!
//! **Values.** One function reads a value for a style property
//! ([`Checker::look_value`]), by what the property takes ([`Takes`]): a
//! number of points, a percent, a color (a token of the theme, or `#` and
//! hex), one of its words written bare or quoted, or the sides of a box
//! quoted (`"64 24 34"`). A value written out, bare or as a part of quoted
//! text, is read into one small form ([`Literal`]) and read from there by
//! one function ([`Checker::literal`]), so `-10%` and `"-10%"` are taken
//! or refused alike; quoted text is read part by part as each part is
//! written bare ([`Checker::look_text`]). A size is at least 0, as CSS
//! has it; only a margin and `letter-spacing` go below ([`Sign`]). On a
//! tag, a choice between values written out, `(on ? "ink" : "mist")`, is
//! each side read as it is alone and one value that chooses between them
//! ([`Shown::Chosen`]); any other value is read as the view runs, and its
//! type is held to what the property takes. In a style, every value is
//! written out. A value it accepts is
//! one the emitter holds or leaves undrawn, and never one it faults on: a
//! number written out past what a property holds (an `f32`) is held to the
//! largest of its sign ([`held`]).
//!
//! **Styles.** A style starts from another with `from`; the styles and
//! their `from`s are a graph walked once ([`graph::walk`]), so a chain of
//! any length is worked out base first, each style's look once, and a
//! style that starts from itself, however far round, is refused
//! (`style.from_itself`). A style's look is each property once, its
//! base's first, its own replacing the one of the same name.
//!
//! **Sides and corners.** A `padding`, `margin` or `border-radius` is
//! placed as its four longhands (`padding-top`, `padding-right`, ..., or
//! `border-top-left-radius`, ...) wherever it is written: in a style, a
//! style's part, an element's own attributes and a use's. A longhand
//! written later replaces one written earlier, as a later declaration does
//! in CSS, so `padding=24 padding-top=0` is 0 at the top and 24 at the
//! other sides, and `border-radius=16 border-bottom-left-radius=0` keeps
//! the other three corners at 16. A style, a part, a choice and an
//! element's own attributes then each give a longhand as they give any
//! property. Once resolved on an element (`borders_resolved`), a uniform
//! `border-radius` (like `border-width`, `border-color`, `border-style`)
//! collapses back to its shorthand, while `padding` and `margin` stay as
//! their four sides.
//!
//! **Classes.** `class=` names a style, or chooses one of two as the view
//! runs (`(on ? CardOn : Card)`). The style's attributes are
//! placed on the element before its own, and its own win
//! ([`Checker::placed`]). Where the styles chosen between do not agree on
//! a property, the element holds one value that chooses too
//! ([`Shown::Chosen`]); a style that leaves the property out gives the
//! element's default ([`Shown::Unset`]). So what draws the look reads one
//! value for each property and never reads a style. A style's look is
//! copied onto each element that takes it: the work is the product of the
//! two counts, paid for from the budget, as a route row's props are.
//!
//! **Parts.** A style's `:disabled` part is its look while the element's
//! `disabled=` holds, carried beside each value it gives
//! ([`AttributeDecl::disabled`]). Its `:checked` part is its look while a
//! radio's `checked=` holds, folded into the value as one that chooses.
//! Where both give a property, `:disabled` wins.
//!
//! **Fonts.** A `font` names a font's files, one for any weight or one for
//! each weight or range of weights, upright or italic, and is known in
//! every file of the Experience ([`Checker::declare_font`]). A text's
//! `font-family` names one in quotes, and its face is chosen here, where
//! the view is written, from its `font-style` and then its `font-weight`
//! as CSS matches a face ([`nearest`]): the element then carries the
//! face's path ([`ElementDecl::face`]), and its `font-family` and
//! `font-style` leave its attributes ([`Checker::face`]). A text with no
//! `font-family` draws in the phone's own font, upright or italic.
//!
//! [`ElementDecl::face`]: crate::checked::ElementDecl::face

use crate::hashed::{HashMap, HashSet};
use crate::limits::{MAX_ASSET_BYTES, MAX_ASSET_MB, MAX_ASSETS_BYTES, MAX_ASSETS_MB, MAX_NAME_BYTES};

use super::expected::Condition;
use super::expr::NotMember;
use super::graph::{self, Edge};
use super::near::{Pick, What};
use super::{Checker, Cx, FontInfo, Given, Item, Site, TokenInfo};
use crate::checked::{AttributeDecl, AttributeFrom, Calc, Colors, Expr, ExprKind, FaceDecl, FaceFile, Inset, Length, Shown, StyleLine, StyleLines, TokenId, Tree, Ty};
use crate::refusals::{self as ids, Edit, Raised, Remedy, Seen, Written};
use crate::syntax::{self as syn, Span};
use crate::words::{self, Sign, Takes};
use primer_plan::TextStyle;
use primer_plan::property::look::{Weighed, drawn_slant, nearest};

/// One property of a style's look, and its value: a side of a property of
/// sides is a row of its own, named by its longhand.
#[derive(Debug, Clone)]
pub(super) struct Row<'a> {
    pub name: &'a str,
    /// Where its name is written: a side's, where its property of sides is.
    pub at: Span,
    /// Where it is written.
    pub span: Span,
    /// The file it is written in.
    pub file: usize,
    pub value: Shown,
}

impl Row<'_> {
    /// The line it is written on, in its file.
    fn line(&self) -> StyleLine {
        StyleLine { file: self.file, span: self.span }
    }
}

/// Where a value of the look is written.
#[derive(Debug, Clone, Copy)]
pub(super) enum Within {
    /// In a style: written out, with nothing to read.
    Style,
    /// On a tag in this component's view.
    Tag(usize),
}

/// One file of a font, checked: the weights it draws, the lightest first,
/// whether it draws italic text, and its row of the folder.
#[derive(Debug, Clone, Copy)]
pub(super) struct Face<'a> {
    pub(super) weights: (f64, f64),
    pub(super) italic: bool,
    pub(super) path: &'a str,
    /// Where its path is written, in the file that declares the font.
    at: Span,
    bytes: u64,
    /// Whether it was refused as too large where a text first drew in it,
    /// so it is not refused again.
    pub(super) too_large: bool,
}

impl Weighed for Face<'_> {
    fn weights(&self) -> (f64, f64) {
        self.weights
    }

    fn italic(&self) -> bool {
        self.italic
    }
}

impl Weighed for FaceFile {
    fn weights(&self) -> (f64, f64) {
        self.weights
    }

    fn italic(&self) -> bool {
        self.italic
    }
}

/// What `class=` gives an element: a style, or one of two chosen as the
/// view runs.
#[derive(Debug, Clone)]
pub(super) enum Choice {
    Style(usize),
    If { condition: Expr, then: Box<Choice>, otherwise: Box<Choice> },
}

impl<'a> Checker<'a> {
    // ---- The theme --------------------------------------------------------

    /// Records a `theme` (or `theme from "<module>"`) declaration during Phase 2.
    /// At most one `theme` may be declared per package (or across the app's own
    /// files); a second in the same scope is refused (`syntax.twice`). Full
    /// `theme from` resolution and token merging run in [`Self::resolve_themes`]
    /// immediately after `bring_in` resolves module imports.
    pub(super) fn declare_theme(&mut self, file: usize, theme: &'a syn::Theme, exported: bool, package_visible: bool) {
        let scope_pkg = self.files.get(file).and_then(|info| info.package);
        if let Some(first) = self
            .meter
            .each(&self.theme_decls)
            .find(|decl| decl.package == scope_pkg)
        {
            let message = match scope_pkg {
                Some(pkg) => format!("package `{pkg}` has one `{}`, and this is a second", words::THEME),
                None => format!("an Experience has one `{}`, and this is a second", words::THEME),
            };
            let also = vec![Seen { file: first.file, at: first.syntax.word, note: format!("the first `{}` is here", words::THEME) }];
            self.raise(Raised { also, ..Raised::new(file, theme.word, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy()) });
            return;
        }
        if self.theme.is_none() || scope_pkg.is_none() {
            self.theme = Some((file, theme.word));
        }
        self.theme_decls.push(super::ThemeDecl {
            file,
            package: scope_pkg,
            syntax: theme,
            exported,
            package_visible,
        });
    }

    /// Resolves `theme from "<module>"` chains and `use theme from "<module>"`
    /// imports after `bring_in`, computing the merged program token table
    /// (`self.tokens` / `self.token_names`) and per-file visibility
    /// (`self.theme_visible_files`).
    pub(super) fn resolve_themes(
        &mut self,
        index: &super::ModuleIndex,
        exports: &[HashMap<&'a str, super::Exported>],
    ) {
        // Validate duplicate token names and unquoted `light-dark(...)` inside
        // every declared theme block first, so errors are reported even if a
        // library's theme is later overridden by the consuming app.
        let decl_count = self.theme_decls.len();
        for idx in self.meter.each(0..decl_count) {
            let (file, syntax) = {
                let Some(decl) = self.theme_decls.get(idx) else { continue };
                (decl.file, decl.syntax)
            };
            let mut seen_local: HashMap<&'a str, Span> = HashMap::new();
            for token in self.meter.each(&syntax.tokens) {
                if let Some(&first_at) = seen_local.get(token.name.text.as_str()) {
                    let message = format!("`{}` names a token of the theme twice", token.name.text);
                    let ways = [
                        "give this token a name no other token of the theme has".to_string(),
                        "remove it".to_string(),
                    ];
                    let fix = Remedy::one_of(Written::TokenTwice, "", &ways, ".");
                    self.declared_twice(file, &token.name, message, Some(first_at), fix);
                    continue;
                }
                seen_local.insert(token.name.text.as_str(), token.name.span);
                if let Some(at) = token.unquoted {
                    self.theme_unquoted(file, token, at);
                }
            }
        }

        // Map declaring file -> index in `theme_decls`.
        let mut by_file: HashMap<usize, usize> = HashMap::new();
        for (idx, decl) in self.meter.each(self.theme_decls.iter().enumerate()) {
            by_file.insert(decl.file, idx);
        }

        // Resolve each `theme from "<spec>"` parent pointer.
        self.meter.charge(decl_count);
        let mut parent_of: Vec<Option<usize>> = vec![None; decl_count];
        for idx in self.meter.each(0..decl_count) {
            let (file, syntax) = {
                let Some(decl) = self.theme_decls.get(idx) else { continue };
                (decl.file, decl.syntax)
            };
            let Some(from_text) = &syntax.from else { continue };
            let resolution = index.resolved_theme_from(file);
            let target_file = match resolution {
                super::UseResolution::File(to) => *to,
                super::UseResolution::BlockedLocal => {
                    let here_path = self.files.get(file).map_or("", |info| info.path);
                    let message = format!("external library `{here_path}` cannot extend Experience file `{}`", from_text.text);
                    self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                    continue;
                }
                super::UseResolution::PrivateModule(pkg) => {
                    let message = format!(
                        "`{}` is a private module of package `{pkg}` and is not exported in its `nux.toml` `[exports]`",
                        from_text.text
                    );
                    self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                    continue;
                }
                super::UseResolution::NotDirectDependency { importer, target } => {
                    let message = format!(
                        "package `{target}` is not a direct dependency of {importer}; add `{target}` under `[dependencies]` in `nux.toml`"
                    );
                    self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                    continue;
                }
                super::UseResolution::Ambiguous { first_package, second_package } => {
                    let message = format!(
                        "`{}` is ambiguous: exported by both `{first_package}` and `{second_package}`",
                        from_text.text
                    );
                    self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                    continue;
                }
                super::UseResolution::NotFound => {
                    let message = format!("no file handed in, and no library the compiler ships, is `{}`", from_text.text);
                    self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                    continue;
                }
            };
            // Resolve through `Exported::Theme(origin_file)` re-exports too.
            let origin_file = if by_file.contains_key(&target_file) {
                let target_exported = exports
                    .get(target_file)
                    .is_some_and(|m| m.contains_key(words::THEME));
                let same_pkg = self.same_external_package(file, target_file) || file == target_file;
                if target_exported || same_pkg {
                    Some(target_file)
                } else {
                    let message = format!(
                        "`{}` is declared in `{}` without `export`, so other files cannot extend it",
                        words::THEME,
                        from_text.text
                    );
                    self.refuse(file, from_text.span, ids::USE_NOT_EXPORTED, message, ids::USE_NOT_EXPORTED.remedy());
                    None
                }
            } else if let Some(super::Exported::Theme(origin)) = exports
                .get(target_file)
                .and_then(|m| m.get(words::THEME))
                .copied()
            {
                Some(origin)
            } else {
                let message = format!("`{}` declares no `{}` to extend", from_text.text, words::THEME);
                self.refuse(file, from_text.span, ids::USE_NOT_FOUND, message, ids::USE_NOT_FOUND.remedy());
                None
            };
            if let Some(origin) = origin_file
                && let Some(&parent_idx) = by_file.get(&origin)
            {
                parent_of[idx] = Some(parent_idx);
            }
        }

        // Detect `theme from` cycles and break cycle edges so merging terminates cleanly.
        self.meter.charge(decl_count);
        let mut state: Vec<u8> = vec![0; decl_count]; // 0 = unvisited, 1 = visiting, 2 = done
        for start in self.meter.each(0..decl_count) {
            if state[start] != 0 {
                continue;
            }
            let mut path: Vec<usize> = Vec::new();
            let mut cur = Some(start);
            while let Some(u) = cur {
                if !self.meter.charge(1) {
                    break;
                }
                if state[u] == 1 {
                    // Cycle closes at `u`; refuse on the edge entering `u` (the last node in `path`).
                    if let Some(&breaker) = path.last()
                        && let Some(decl) = self.theme_decls.get(breaker)
                        && let Some(from_text) = &decl.syntax.from
                    {
                        let here_path = self.files.get(decl.file).map_or("", |info| info.path);
                        let message = if breaker == u {
                            format!("`{here_path}`'s `{}` extends itself", words::THEME)
                        } else {
                            format!(
                                "`{here_path}`'s `{}` extends `{}` in a circle",
                                words::THEME,
                                from_text.text
                            )
                        };
                        self.refuse(decl.file, from_text.span, ids::THEME_CIRCLE, message, ids::THEME_CIRCLE.remedy());
                        parent_of[breaker] = None;
                    }
                    break;
                }
                if state[u] == 2 {
                    break;
                }
                state[u] = 1;
                path.push(u);
                cur = parent_of[u];
            }
            for node in self.meter.each(path) {
                state[node] = 2;
            }
        }

        // Validate primary-scope `use theme from "..."` imports by distinct
        // declaration origin:
        // - Importing the same `theme` declaration (e.g. `use theme from "./tokens"`
        //   where `tokens.pr` holds the app's only theme, or importing the same
        //   library theme from two app files) is allowed.
        // - Combining a local `theme` with an import of a DIFFERENT theme
        //   declaration, or importing two distinct external themes, is refused
        //   with `syntax.twice`.
        let primary_pkg = self.library_package;
        let primary_decl_idx = self.meter.each(&self.theme_decls).position(|d| d.package == primary_pkg);
        let primary_decl_file = primary_decl_idx.map(|idx| self.theme_decls[idx].file);
        let imports: Vec<(usize, usize, Span)> = self.theme_imports.clone();
        let mut primary_imported: Option<(usize, usize, Span)> = None;
        for (imp_file, origin, imp_span) in self.meter.each(imports) {
            let imp_is_primary = self.files.get(imp_file).is_some_and(|info| !info.is_library());
            if !imp_is_primary {
                continue;
            }
            if let Some(p_idx) = primary_decl_idx {
                let p_file = self.theme_decls[p_idx].file;
                if origin != p_file {
                    let p_word = self.theme_decls[p_idx].syntax.word;
                    let message = format!(
                        "an Experience has one `{}`; use `{} from \"...\"` instead of combining `use {}` with a local `{}`",
                        words::THEME,
                        words::THEME,
                        words::THEME,
                        words::THEME
                    );
                    let also = vec![Seen {
                        file: p_file,
                        at: p_word,
                        note: format!("the local `{}` is here", words::THEME),
                    }];
                    self.raise(Raised {
                        also,
                        ..Raised::new(imp_file, imp_span, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy())
                    });
                }
            } else if let Some((first_origin, first_file, first_span)) = primary_imported {
                if origin != first_origin {
                    let message = format!(
                        "an Experience has one `{}`; this imports a second `{}`",
                        words::THEME,
                        words::THEME
                    );
                    let also = vec![Seen {
                        file: first_file,
                        at: first_span,
                        note: format!("the first `{}` is brought in here", words::THEME),
                    }];
                    self.raise(Raised {
                        also,
                        ..Raised::new(imp_file, imp_span, ids::SYNTAX_TWICE, message, ids::SYNTAX_TWICE.remedy())
                    });
                }
            } else {
                primary_imported = Some((origin, imp_file, imp_span));
            }
        }
        let primary_imported_origin = primary_imported.map(|(origin, _, _)| origin);

        // Helper: resolves a single `theme from` chain base-first into an
        // ordered `(name, token)` list with child overrides winning over base.
        let resolve_chain = |start_idx: usize, meter: &super::meter::Meter| -> Vec<&'a syn::ThemeToken> {
            let mut chain: Vec<usize> = Vec::new();
            let mut cur = Some(start_idx);
            let mut guard = 0usize;
            while let Some(u) = cur {
                if !meter.charge(1) || guard > decl_count {
                    break;
                }
                guard = guard.saturating_add(1);
                chain.push(u);
                cur = parent_of[u];
            }
            chain.reverse(); // base first, child last
            let mut local_tokens: Vec<&'a syn::ThemeToken> = Vec::new();
            let mut local_names: HashMap<&'a str, usize> = HashMap::new();
            for idx in meter.each(chain) {
                let Some(decl) = self.theme_decls.get(idx) else { continue };
                for token in meter.each(&decl.syntax.tokens) {
                    let name = token.name.text.as_str();
                    if let Some(&existing) = local_names.get(name) {
                        if let Some(slot) = local_tokens.get_mut(existing) {
                            *slot = token;
                        }
                    } else {
                        let id = local_tokens.len();
                        local_names.insert(name, id);
                        local_tokens.push(token);
                    }
                }
            }
            local_tokens
        };

        // Collect theme declaration origins that were publicly re-exported by a
        // non-private module (e.g. `export use theme from "./tokens"`).
        let mut publicly_reexported_origins: HashSet<usize> = HashSet::new();
        for (fi, exp_map) in self.meter.each(exports.iter().enumerate()) {
            let is_private_mod = self.files.get(fi).is_some_and(|info| info.private_module);
            if !is_private_mod
                && let Some(super::Exported::Theme(origin)) = exp_map.get(words::THEME).copied()
            {
                publicly_reexported_origins.insert(origin);
            }
        }

        let is_decl_public = |decl: &super::ThemeDecl<'a>| -> bool {
            decl.exported || publicly_reexported_origins.contains(&decl.file)
        };

        let decl_visibility = |decl: &super::ThemeDecl<'a>| -> super::TokenVisibility<'a> {
            if is_decl_public(decl) {
                super::TokenVisibility::Public
            } else if let Some(pkg) = decl.package {
                super::TokenVisibility::Package(pkg)
            } else {
                super::TokenVisibility::File(decl.file)
            }
        };

        let mut tokens: Vec<TokenInfo<'a>> = Vec::new();
        let mut token_names: HashMap<&'a str, usize> = HashMap::new();
        let mut private_token_names: HashMap<(super::TokenVisibility<'a>, &'a str), usize> = HashMap::new();

        // 1. Primary theme (app/standalone-lib `theme [from ...]`, or app `use theme from ...`).
        if let Some(p_idx) = primary_decl_idx {
            let vis = decl_visibility(&self.theme_decls[p_idx]);
            let resolved = resolve_chain(p_idx, &self.meter);
            for token in self.meter.each(resolved) {
                let name = token.name.text.as_str();
                let id = tokens.len();
                if vis == super::TokenVisibility::Public {
                    token_names.insert(name, id);
                } else {
                    private_token_names.insert((vis, name), id);
                }
                tokens.push(TokenInfo { syntax: token, visibility: vis });
            }
        } else if let Some(origin_file) = primary_imported_origin
            && let Some(&origin_idx) = by_file.get(&origin_file)
        {
            let resolved = resolve_chain(origin_idx, &self.meter);
            for token in self.meter.each(resolved) {
                let name = token.name.text.as_str();
                let id = tokens.len();
                token_names.insert(name, id);
                tokens.push(TokenInfo { syntax: token, visibility: super::TokenVisibility::Public });
            }
        }

        // 2. Remaining imported library themes contribute missing fallback
        //    tokens. Resolve leaf (derived) themes before their bases so child
        //    overrides win over base values while preserving each theme's
        //    export privacy (`TokenVisibility`), keeping same-named private
        //    tokens scoped independently per package/file.
        self.meter.charge(decl_count);
        let mut is_parent: Vec<bool> = vec![false; decl_count];
        for p in self.meter.each(parent_of.iter().flatten().copied()) {
            if let Some(slot) = is_parent.get_mut(p) {
                *slot = true;
            }
        }
        for pass_parents in [false, true] { // unmetered: two passes (derived leaves first, then bases)
            for idx in self.meter.each(0..decl_count) {
                if is_parent.get(idx).copied().unwrap_or(false) != pass_parents {
                    continue;
                }
                let Some(decl) = self.theme_decls.get(idx) else { continue };
                let vis = decl_visibility(decl);
                let resolved = resolve_chain(idx, &self.meter);
                for token in self.meter.each(resolved) {
                    let name = token.name.text.as_str();
                    if vis == super::TokenVisibility::Public {
                        if !token_names.contains_key(name) {
                            let id = tokens.len();
                            token_names.insert(name, id);
                            tokens.push(TokenInfo { syntax: token, visibility: vis });
                        }
                    } else if !private_token_names.contains_key(&(vis, name)) {
                        let id = tokens.len();
                        private_token_names.insert((vis, name), id);
                        tokens.push(TokenInfo { syntax: token, visibility: vis });
                    }
                }
            }
        }

        self.tokens = tokens;
        self.token_names = token_names;
        self.private_token_names = private_token_names;

        // Compute per-file visibility of public theme tokens:
        // - If the consuming app (or an exported/re-exported library theme)
        //   establishes an effective public theme, both app files AND
        //   theme-neutral external library components see those public tokens.
        // - Unexported private tokens are gated per-scope via
        //   `private_token_names` inside `Checker::visible_token` so they never
        //   leak across scopes or collide with other packages' private tokens.
        let effective_public_theme = primary_imported_origin.is_some()
            || primary_decl_idx.is_some_and(|idx| is_decl_public(&self.theme_decls[idx]))
            || self.meter.each(&self.theme_decls).any(|d| is_decl_public(d))
            || self.theme_exported;
        let mut visible: HashSet<usize> = HashSet::new();
        for (fi, info) in self.meter.each(self.files.iter().enumerate()) {
            if !info.is_library() {
                if effective_public_theme
                    || primary_decl_file == Some(fi)
                    || (self.library_package.is_some() && primary_decl_idx.is_some())
                {
                    visible.insert(fi);
                }
            } else if info.external {
                let pkg = info.package;
                let own_pkg_has_theme = self.meter.each(&self.theme_decls).any(|d| {
                    d.file == fi
                        || (d.package_visible && d.package.is_some() && d.package == pkg)
                });
                let file_imports_theme = self.meter.each(&self.theme_imports).any(|(imp_f, _, _)| *imp_f == fi);
                if effective_public_theme || own_pkg_has_theme || file_imports_theme {
                    visible.insert(fi);
                }
            }
        }
        self.theme_visible_files = visible;
    }

    /// `value.unquoted` at `at`: `token`'s `light-dark()`, written there
    /// bare, where a token's value takes it in quotes. The token is still
    /// declared, with its colors. The edit quotes what is written, as
    /// written, when it reads in quotes ([`Self::look_edit`]).
    fn theme_unquoted(&mut self, file: usize, token: &syn::ThemeToken, at: Span) {
        let name = token.name.text.as_str();
        let written = self.written_at(file, at).unwrap_or_default();
        let message = format!("a token's `{}()` is written in quotes, and `{name}`'s is written bare", words::LIGHT_DARK);
        let write = if written.is_empty() { None } else { self.look_edit(file, at, Reading::Token(written)) };
        let fix = match &write {
            Some(edit) => Remedy::written(Written::ThemeUnquoted, format!("Write `{name} = {}`.", edit.text)),
            None => ids::VALUE_UNQUOTED.remedy(),
        };
        self.raise(Raised { write, ..Raised::new(file, at, ids::VALUE_UNQUOTED, message, fix) });
    }

    // ---- Fonts ------------------------------------------------------------

    /// A `font`: known by its name in every file. One declared again with
    /// the same files, weight for weight, is the one font; with other
    /// files it is refused at its name (`font.twice`). Each file is a file
    /// of the folder (`asset.missing`) and a TTF or OTF file (`asset.kind`), and
    /// gives weights no other file of the font of its slant gives
    /// (`font.twice`): a weight has one upright file and one italic. A font
    /// with any of them refused, or a line beneath it the reader refused,
    /// is known with no files: nothing draws in it, and a `font-family`
    /// that names it is not refused again.
    pub(super) fn declare_font(&mut self, file: usize, font: &'a syn::Font) {
        let name = font.name.text.as_str();
        self.meter.charge(name.len());
        let mut faces: Vec<Face<'a>> = Vec::new();
        let mut refused = font.broken;
        for (index, written) in self.meter.each(font.faces.iter().enumerate()) {
            let weights = written.weights.unwrap_or(words::WEIGHTS);
            let earlier = font.faces.get(..index).unwrap_or_default();
            let overlapped = self.meter.each(earlier).find(|other| {
                let (light, heavy) = other.weights.unwrap_or(words::WEIGHTS);
                other.italic == written.italic && light <= weights.1 && weights.0 <= heavy
            });
            if let Some(other) = overlapped {
                let message = format!("`{name}` gives a weight two files");
                let also = vec![Seen { file, at: other.path.span, note: "its other file is here".to_string() }];
                self.raise(Raised { also, ..Raised::new(file, written.span, ids::FONT_TWICE, message, ids::FONT_TWICE.remedy()) });
                refused = true;
                continue;
            }
            let path = written.path.text.as_str();
            let Some(row) = self.asset_row(file, written.path.span, path) else {
                refused = true;
                continue;
            };
            if !self.font_file(file, &written.path, row.kind) {
                refused = true;
                continue;
            }
            faces.push(Face { weights, italic: written.italic, path: row.path, at: written.path.span, bytes: row.bytes, too_large: false });
        }
        if refused {
            faces.clear();
        }
        // The upright faces first, then the italic ones ([`nearest`]). The
        // faces of one slant never share a weight, so the lightest first is
        // one order by either end of their weights.
        self.meter.charge(faces.len());
        faces.sort_by(|one, other| one.italic.cmp(&other.italic).then(one.weights.0.total_cmp(&other.weights.0)));
        if let Some(&first) = self.font_names.get(name) {
            let Some(info) = self.fonts.get(first) else { return };
            let (first_file, first_syntax) = (info.file, info.syntax);
            // A line the reader refused may have been the one that differs.
            if first_syntax.broken || font.broken || refused || self.same_resolved_faces(&info.faces, &faces) {
                return;
            }
            let message = format!("`{name}` is declared again with other files: a font has one set of files in an Experience");
            let also = vec![Seen { file: first_file, at: first_syntax.name.span, note: format!("the first `{name}` is here") }];
            self.raise(Raised { also, ..Raised::new(file, font.name.span, ids::FONT_TWICE, message, ids::FONT_TWICE.remedy()) });
            return;
        }
        self.font_names.insert(name, self.fonts.len());
        self.fonts.push(FontInfo { file, syntax: font, faces });
    }

    /// Whether two sorted resolved font face sets name the exact same canonical
    /// files, weight for weight and slant for slant.
    fn same_resolved_faces(&self, one: &[Face<'a>], other: &[Face<'a>]) -> bool {
        one.len() == other.len()
            && self.meter.each(one.iter().zip(other)).all(|(one, other)| {
                self.meter.charge(one.path.len());
                one.weights == other.weights && one.italic == other.italic && one.path == other.path
            })
    }

    /// Whether the file of the folder at `path`, of the kind `kind`, is a
    /// font's file the phone draws in: a font, named with one of
    /// [`words::FACE_SUFFIXES`]. Anything else is refused at its path
    /// (`asset.kind`).
    fn font_file(&mut self, file: usize, path: &syn::Text, kind: crate::AssetKind) -> bool {
        let named = path.text.rsplit_once('.').is_some_and(|(_, suffix)| words::FACE_SUFFIXES.iter().any(|known| suffix.eq_ignore_ascii_case(known))); // unmetered: a fixed list of words
        if kind == crate::AssetKind::Font && named {
            return true;
        }
        let message = match kind {
            crate::AssetKind::Picture { .. } => format!("`{}` is a picture, and a `{}` names {}", path.text, words::FONT, face_files()),
            crate::AssetKind::Video { .. } => format!("`{}` is a video, and a `{}` names {}", path.text, words::FONT, face_files()),
            _ => format!("`{}` is not {}", path.text, face_files()),
        };
        self.refuse(file, path.span, ids::ASSET_KIND, message, ids::ASSET_KIND.remedy());
        false
    }

    /// `font-family`'s value written in quotes: the name of a font of the
    /// Experience, or refused (`font.unknown`).
    fn family(&mut self, file: usize, property: &str, name: &str, at: Span) -> Option<Shown> {
        self.meter.charge(name.len());
        if self.font_names.contains_key(name) {
            return Some(Shown::Fixed(Expr { span: at, ty: Ty::Text, kind: ExprKind::Text(name.to_string()) }));
        }
        self.unknown_font(file, property, name, at);
        None
    }

    /// Refuses a `font-family` that names no font of the Experience
    /// (`font.unknown`), with the edit to the one font spelled near it,
    /// quoted, when there is one and it reads there
    /// ([`Self::look_edit`]). Not where a file's top lines could not all
    /// be read: a line refused there may have declared it.
    fn unknown_font(&mut self, file: usize, property: &str, name: &str, at: Span) {
        if self.tops_lost {
            return;
        }
        let said = format!("no font is named `{name}`");
        let fonts: Vec<&'a str> = self.meter.each(&self.fonts).map(|info| info.syntax.name.text.as_str()).collect();
        let pick = self.pick(name, |visit| {
            for font in fonts { // unmetered: charged by the visit
                visit(font, What::Word("a font of the Experience"));
            }
        });
        let fix = ids::FONT_UNKNOWN.remedy();
        match pick {
            Pick::One(near, _) => {
                let write = self.look_edit(file, at, Reading::Quoted { property, takes: Takes::Family, text: near });
                let message = format!("{said}; `{near}` is a font of the Experience");
                self.raise(Raised { write, ..Raised::new(file, at, ids::FONT_UNKNOWN, message, fix) });
            }
            _ => self.refuse(file, at, ids::FONT_UNKNOWN, said, fix),
        }
    }

    /// The face `element`'s text draws in, from the `font-family` and the
    /// `font-style` among `attributes`, its own or its style's, which leave
    /// them, and its `font-weight`: with `font-family`, the face of the font
    /// it names that its slant and then its weight match, as CSS matches
    /// one ([`nearest`]); with none, the phone's own font, italic for
    /// `font-style=italic`. Where a weight or a slant is worked out as the
    /// view runs, or chosen between styles, and the values it may take
    /// draw in more than one face, the text switches between them as the
    /// machine writes it ([`FaceDecl::Running`]); one function matches a
    /// face to a weight and slant either way. Each shows what it holds
    /// under the element's `disabled=` ([`AttributeDecl::held`]), as the
    /// look's records do. A `font-family` worked out as the view runs is
    /// refused (`font.runs`). Either given to an element that shows no
    /// text is refused (`style.text_only`). A text refused draws in the
    /// phone's own upright face.
    pub(super) fn face(
        &mut self,
        file: usize,
        element: &'a syn::Element,
        shows_text: bool,
        is_run: bool,
        disabled: Option<&Shown>,
        attributes: &mut Vec<AttributeDecl>,
    ) -> FaceDecl {
        let family = self.taken(attributes, words::FONT_FAMILY);
        let style = self.taken(attributes, words::FONT_STYLE);
        if !shows_text {
            for given in [&family, &style].into_iter().flatten() { // unmetered: two
                let at = self.written_on(element, &given.name.text);
                let message = format!("`{}` is a text's look, and this `{}` shows no text", given.name.text, element.tag.text);
                self.refuse(file, at, ids::STYLE_TEXT_ONLY, message, ids::STYLE_TEXT_ONLY.remedy());
            }
            return FaceDecl::UPRIGHT;
        }
        let slants = match style.as_ref().map(|style| style.held(disabled)) {
            None => (true, false),
            Some((value, part)) => {
                let (upright, italic) = self.slants(value);
                let (part_upright, part_italic) = part.map_or((false, false), |(_, part)| self.slants(part));
                (upright || part_upright, italic || part_italic)
            }
        };
        let weight = self.meter.each(attributes.iter()).find(|attribute| attribute.name.text == words::FONT_WEIGHT);
        let weights = match weight.map(|weight| weight.held(disabled)) {
            None => Some(vec![primer_plan::property::words::NORMAL_WEIGHT]),
            Some((value, part)) => {
                let mut weights = Vec::new();
                let known = self.weights(value, &mut weights) && part.is_none_or(|(_, part)| self.weights(part, &mut weights));
                known.then_some(weights)
            }
        };
        let family_at = family.as_ref().map_or(element.tag.span, |f| self.written_on(element, &f.name.text));
        self.font_face(file, family_at, is_run, (family, disabled), style, slants, weights).unwrap_or(FaceDecl::UPRIGHT)
    }

    /// Expands `font="..."` shorthand on an instance override's attributes into
    /// `font-size` and `font-weight` wherever the override did not already give them.
    pub(super) fn expand_font_shorthand(&self, ov_attrs: &mut Vec<AttributeDecl>) {
        let Some(font) = self.taken(ov_attrs, words::FONT) else { return };
        let parts: [(&str, fn(TextStyle) -> Calc); 2] = [
            (words::FONT_SIZE, Calc::StyleSize),
            (words::FONT_WEIGHT, Calc::StyleWeight),
        ];
        for (name, part) in parts { // unmetered: two
            let already = self.meter.each(ov_attrs.iter()).any(|a| a.name.text == name);
            if !already {
                let value = self.styled(&font.value, part);
                ov_attrs.push(AttributeDecl {
                    span: font.span,
                    name: syn::Name { text: name.to_owned(), span: font.name.span },
                    value,
                    from: font.from,
                    disabled: None,
                    lines: font.lines,
                });
            }
        }
    }

    /// Validates that every font face reachable by an override's combined
    /// `(family, slants, weights)` fits within the asset size limits without
    /// duplicating any `AttributeDecl` or `Expr` per run.
    pub(super) fn check_override_font_fits(&mut self, family: Option<&str>, slants: (bool, bool), weights: Option<&[f64]>) {
        let Some(name) = family else { return };
        let Some(&font) = self.font_names.get(name) else { return };
        let faces = self.fonts.get(font).map(|info| info.faces.clone()).unwrap_or_default();
        let reached = match faces.as_slice() {
            [] => return,
            [_] => vec![0],
            _ => self.faces_reached(&faces, slants, weights),
        };
        for at in self.meter.each(reached) {
            if !self.face_fits(font, at) {
                return;
            }
        }
    }

    /// [`Checker::face`] once `font-family` and `font-style` have left the
    /// element's `attributes`: `family`, held under the element's
    /// `disabled=`; `style`, the `font-style`, as `slants`, whether it may
    /// be upright and whether italic; and `weights`, each weight it may
    /// take, `None` where it is worked out as the view runs. `None` for a
    /// text refused, and for one in a font refused where it is declared,
    /// which draws nothing.
    #[allow(clippy::too_many_arguments)]
    fn font_face(
        &mut self,
        file: usize,
        family_at: Span,
        is_run: bool,
        (family, disabled): (Option<AttributeDecl>, Option<&Shown>),
        style: Option<AttributeDecl>,
        slants: (bool, bool),
        weights: Option<Vec<f64>>,
    ) -> Option<FaceDecl> {
        let name = match &family {
            None => None,
            Some(family) => {
                let (value, part) = family.held(disabled);
                let name = self.written_family(value);
                let fixed = match (&name, part) {
                    (Some(_), Some((_, part))) => self.written_family(part) == name,
                    (named, None) => named.is_some(),
                    (None, Some(_)) => false,
                };
                match name.filter(|_| fixed) {
                    Some(name) => name,
                    None => {
                        let message = format!("`{}` here is not a font's name written out", words::FONT_FAMILY);
                        let fix = if is_run {
                            Remedy::here(
                                Written::FontRunsRun,
                                "Write the paragraph once under each side of an `if`, with that run's own `font-family` on each side.",
                            )
                        } else {
                            ids::FONT_RUNS.remedy()
                        };
                        self.refuse(file, family_at, ids::FONT_RUNS, message, fix);
                        return None;
                    }
                }
            }
        };
        // No `font-family`, or no style chosen gives one, whatever holds:
        // the phone's own font, which has an upright face and an italic,
        // each of every weight.
        let Some(name) = name else {
            return Some(match slants {
                (true, true) => {
                    let face = |italic| FaceFile { weights: words::WEIGHTS, italic, path: None };
                    FaceDecl::Running { files: vec![face(false), face(true)], slant: style }
                }
                (_, italic) => FaceDecl::Platform { italic },
            });
        };
        let font = *self.font_names.get(name.as_str())?;
        let faces = self.fonts.get(font).map(|info| info.faces.clone()).unwrap_or_default();
        let reached = match faces.as_slice() {
            // A font refused where it is declared draws nothing.
            [] => return None,
            // One file takes any weight and slant.
            [_] => vec![0],
            _ => self.faces_reached(&faces, slants, weights.as_deref()),
        };
        let mut files = Vec::new();
        for &at in self.meter.each(&reached) {
            if !self.face_fits(font, at) {
                return None;
            }
            let face = faces.get(at)?;
            self.meter.charge(face.path.len());
            files.push(FaceFile { weights: face.weights, italic: face.italic, path: Some(face.path.to_string()) });
        }
        match files.len() {
            0 => None,
            1 => files.pop().and_then(|one| one.path).map(FaceDecl::File),
            _ => Some(FaceDecl::Running { files, slant: style }),
        }
    }

    /// The faces of `faces` a text may draw in, each once, in their order:
    /// at each slant `slants` allows, the face [`nearest`] matches to each
    /// of `weights`, or every face of that slant where the weight is worked
    /// out as the view runs (`None`).
    fn faces_reached(&self, faces: &[Face<'a>], slants: (bool, bool), weights: Option<&[f64]>) -> Vec<usize> {
        let mut reached = Vec::new();
        for italic in [false, true].into_iter().filter(|&italic| if italic { slants.1 } else { slants.0 }) { // unmetered: two
            match weights {
                Some(weights) => {
                    for &weight in self.meter.each(weights) {
                        self.meter.charge(faces.len());
                        reached.extend(nearest(faces, weight, italic));
                    }
                }
                None => {
                    if let Some((start, drawn)) = drawn_slant(faces, italic) {
                        self.meter.charge(drawn.len());
                        reached.extend(start..start.saturating_add(drawn.len()));
                    }
                }
            }
        }
        // unmetered: the faces of one font, charged as each was reached
        reached.sort_unstable();
        reached.dedup();
        reached
    }

    /// `element`'s `font`, one of the phone's text styles, given as the
    /// style's size and weight where nothing else gives them: a
    /// `font-size` or `font-weight` of its own or of its style wins
    /// wherever it is given, and the style's fills each place it leaves
    /// out, a side of a choice of styles or a part among them. Each is a
    /// read of the environment as the view runs ([`Calc::StyleSize`],
    /// [`Calc::StyleWeight`]); leading stays the face's own. The `font`
    /// leaves the element's `attributes`. Given to an element that shows
    /// no text it is refused (`style.text_only`).
    pub(super) fn text_style(&mut self, file: usize, element: &'a syn::Element, shows_text: bool, attributes: &mut Vec<AttributeDecl>) {
        let Some(font) = self.taken(attributes, words::FONT) else { return };
        if !shows_text {
            let at = self.written_on(element, words::FONT);
            let message = format!("`{}` is a text's look, and this `{}` shows no text", words::FONT, element.tag.text);
            self.refuse(file, at, ids::STYLE_TEXT_ONLY, message, ids::STYLE_TEXT_ONLY.remedy());
            return;
        }
        let parts: [(&str, fn(TextStyle) -> Calc); 2] = [(words::FONT_SIZE, Calc::StyleSize), (words::FONT_WEIGHT, Calc::StyleWeight)];
        for (name, part) in parts { // unmetered: two
            let value = self.styled(&font.value, part);
            let disabled = font.disabled.as_ref().map(|disabled| self.styled(disabled, part));
            match self.meter.each(attributes.iter_mut()).find(|attribute| attribute.name.text == name) {
                Some(given) => {
                    let own = (given.value.clone(), given.lines.value);
                    let took;
                    (given.value, given.lines.value, took) = self.filled((&own.0, own.1), (&value, font.lines.value));
                    // A `:checked` `font` marks only a size or weight it fills.
                    if took {
                        given.lines.checked |= font.lines.checked;
                        if given.lines.checked_line.is_none() {
                            given.lines.checked_line = font.lines.checked_line;
                        }
                        if given.lines.base.is_none() {
                            given.lines.base = font.lines.base;
                        }
                    }
                    // A value the `font` gives whole is written where the
                    // `font` is, as where no attribute was given.
                    if own.0 == Shown::Unset && value != Shown::Unset {
                        (given.span, given.from) = (font.span, font.from);
                    }
                    // While disabled it shows its part where it has one,
                    // else its own value; and the `font`'s likewise, only
                    // where the `font` fills something the attribute left
                    // unset.
                    let held = given.disabled.take().map(|held| (held, given.lines.disabled));
                    let part = match (held, disabled) {
                        (None, None) => None,
                        (Some((held, line)), None) => {
                            let (part, line, _) = self.filled((&held, line), (&value, font.lines.value));
                            Some((part, line))
                        }
                        (Some((held, line)), Some(styled)) => {
                            let (part, line, _) = self.filled((&held, line), (&styled, font.lines.disabled));
                            Some((part, line))
                        }
                        (None, Some(styled)) => {
                            let (part, line, took) = self.filled((&own.0, own.1), (&styled, font.lines.disabled));
                            took.then_some((part, line))
                        }
                    };
                    (given.disabled, given.lines.disabled) = part.map_or((None, None), |(part, line)| (Some(part), line));
                }
                None => {
                    self.meter.charge(name.len());
                    let name = syn::Name { text: name.to_string(), span: font.name.span };
                    attributes.push(AttributeDecl { span: font.span, name, value, from: font.from, disabled, lines: font.lines });
                }
            }
        }
    }

    /// What `shown`, a `font`'s value, gives by `part`, a text style's
    /// size or its weight: the read of the style it names, and for a
    /// choice of styles the read each side gives. Nothing where it names
    /// none. A choice is as deep as `class=` is written, which the reader
    /// bounds.
    fn styled(&self, shown: &Shown, part: fn(TextStyle) -> Calc) -> Shown {
        self.meter.charge(1);
        match shown {
            Shown::Keyword(word) => TextStyle::named(word).map_or(Shown::Unset, |style| Shown::Length(Tree::new(part(style)))),
            Shown::Chosen { condition, then, otherwise } => {
                Shown::Chosen { condition: condition.clone(), then: Box::new(self.styled(then, part)), otherwise: Box::new(self.styled(otherwise, part)) }
            }
            _ => Shown::Unset,
        }
    }

    /// `own`, a `font-size` or a `font-weight` as given, with `styled`
    /// wherever it gives nothing: where it is left out, and on each side
    /// of a choice that leaves it out, from the same side of `styled`. A
    /// side of `class=(on ? A : B)` takes its size and weight
    /// from its own style's `font`, never the other side's, so a side
    /// holds no value its condition rules out. Each comes with the line of
    /// a style it shows, and so does what it gives ([`chosen_line`]),
    /// together with whether `styled` filled any unset side.
    pub(super) fn filled(&self, (own, own_line): (&Shown, Option<StyleLine>), (styled, styled_line): (&Shown, Option<StyleLine>)) -> (Shown, Option<StyleLine>, bool) {
        self.meter.charge(1);
        match own {
            // A side `styled` gives nothing has no line of it.
            Shown::Unset if *styled == Shown::Unset => (Shown::Unset, None, false),
            Shown::Unset => (styled.clone(), styled_line, true),
            Shown::Chosen { condition, then, otherwise } => {
                let then = self.filled((then, own_line), (&self.narrowed(styled, condition, true), styled_line));
                let otherwise = self.filled((otherwise, own_line), (&self.narrowed(styled, condition, false), styled_line));
                let line = chosen_line(condition, then.1, otherwise.1);
                let took = match condition.kind {
                    ExprKind::Boolean(true) => then.2,
                    ExprKind::Boolean(false) => otherwise.2,
                    _ => then.2 || otherwise.2,
                };
                (self.when(condition, then.0, otherwise.0), line, took)
            }
            given => (given.clone(), own_line, false),
        }
    }

    /// What `shown` is where `condition` is `holds`: each choice by that
    /// condition replaced by its side for `holds`, and a choice by another
    /// one kept with each of its sides so taken. The choices of one
    /// element's `class=` copy their conditions from it, so one condition
    /// is one expression wherever it is copied. As deep as `class=` is
    /// written, which the reader bounds.
    fn narrowed(&self, shown: &Shown, condition: &Expr, holds: bool) -> Shown {
        self.meter.charge(1);
        match shown {
            Shown::Chosen { condition: other, then, otherwise } if other == condition => {
                self.narrowed(if holds { then } else { otherwise }, condition, holds)
            }
            Shown::Chosen { condition: other, then, otherwise } => {
                self.when(other, self.narrowed(then, condition, holds), self.narrowed(otherwise, condition, holds))
            }
            other => other.clone(),
        }
    }

    /// The attribute `name` among `attributes`, which leaves them.
    pub(super) fn taken(&self, attributes: &mut Vec<AttributeDecl>, name: &str) -> Option<AttributeDecl> {
        let found = self.meter.each(attributes.iter()).position(|attribute| attribute.name.text == name)?;
        // unmetered: one attribute out of those walked above
        Some(attributes.remove(found))
    }

    /// Where `property` is written for `element`: on its tag, or, given by
    /// a style it takes, at the tag.
    pub(super) fn written_on(&self, element: &syn::Element, property: &str) -> Span {
        self.meter.each(&element.attributes).find(|attribute| attribute.name.text == property).map_or(element.tag.span, |attribute| attribute.span)
    }

    /// The font's name a `font-family`'s value gives where the view is
    /// written: the name written out, or the one each side of a choice of
    /// styles gives; `Some(None)` where no style chosen gives one, the
    /// phone's own font. `None` where it is worked out as the view runs.
    /// A choice is as deep as `class=` is written, which the reader
    /// bounds.
    pub(super) fn written_family(&self, shown: &Shown) -> Option<Option<String>> {
        written_family_with(self.meter, shown)
    }

    /// Whether a `font-style`'s value may draw upright and whether italic:
    /// by its word, upright where none is given; for a choice of styles,
    /// each slant a side gives; either where it is worked out as the view
    /// runs. A choice is as deep as `class=` is written, which the reader
    /// bounds.
    pub(super) fn slants(&self, shown: &Shown) -> (bool, bool) {
        slants_with(self.meter, shown)
    }

    /// Each weight a `font-weight`'s value may take, put in `weights`: the
    /// weight written out, a word's weight, or 400 where none is given;
    /// for a choice of styles, each a side gives. A text style's weight,
    /// which the phone says as the view runs, is its weight at the phone's
    /// default setting ([`TextStyle::default_weight`]). `false` where it is
    /// worked out as the view runs. A choice is as deep as `class=` is
    /// written, which the reader bounds.
    pub(super) fn weights(&self, shown: &Shown, weights: &mut Vec<f64>) -> bool {
        weights_with(self.meter, shown, weights)
    }

    /// Whether the face `face` of the font `font` is within what the phone
    /// takes, of the file and of every file the views show together, each
    /// counted once where a text first draws in it; past either it is
    /// refused at its path where the font is declared (`asset.too_large`),
    /// once.
    fn face_fits(&mut self, font: usize, face: usize) -> bool {
        let Some((declared, written)) = self.fonts.get(font).and_then(|info| Some((info.file, *info.faces.get(face)?))) else { return false };
        if written.too_large {
            return false;
        }
        let path = written.path;
        let counted = self.shown_paths.contains(path);
        let together = if counted { self.shown_bytes } else { self.shown_bytes.saturating_add(written.bytes) };
        let over = if written.bytes > MAX_ASSET_BYTES {
            Some(format!("`{path}` holds {} bytes, and a file is at most {MAX_ASSET_MB} MB", written.bytes))
        } else if together > MAX_ASSETS_BYTES {
            Some(format!("with `{path}`, the files the views show hold {together} bytes together, and an Experience's files together hold at most {MAX_ASSETS_MB} MB"))
        } else {
            None
        };
        if let Some(message) = over {
            if let Some(kept) = self.fonts.get_mut(font).and_then(|info| info.faces.get_mut(face)) {
                kept.too_large = true;
            }
            self.refuse(declared, written.at, ids::ASSET_TOO_LARGE, message, ids::ASSET_TOO_LARGE.remedy());
            return false;
        }
        if !counted {
            self.shown_paths.insert(path.to_owned());
            self.shown_bytes = together;
        }
        true
    }

    // ---- Styles -----------------------------------------------------------

    /// Phase 7, first: every style's look, each worked out once, base
    /// first, whether an element takes it or not.
    pub(super) fn styles(&mut self) {
        // A program with no style spends nothing on them.
        if self.styles.is_empty() {
            return;
        }
        let mut edges: Vec<Vec<Edge>> = Vec::new();
        for style in self.meter.each(0..self.styles.len()) {
            let Some((file, syntax)) = self.styles.get(style).map(|info| (info.file, info.syntax)) else { continue };
            let base = syntax.from.as_ref().and_then(|from| self.style_named(file, &from.text, from.span));
            edges.push(base.map(|to| Edge { to, at: syntax.from.as_ref().map_or(syntax.name.span, |from| from.span) }).into_iter().collect()); // unmetered: at most one edge
        }
        let walked = graph::walk(&edges, self.meter);
        let mut looped = vec![false; self.styles.len()]; // unmetered: one mark for each style, counted above
        for (from, edge) in self.meter.each(walked.loops) {
            let Some(info) = self.styles.get(from) else { continue };
            let (file, name) = (info.file, info.syntax.name.text.clone());
            if let Some(mark) = looped.get_mut(from) {
                *mark = true;
            }
            let message = format!("`{name}` starts from itself, through this `{}`", words::FROM);
            self.refuse(file, edge.at, ids::STYLE_FROM_ITSELF, message, ids::STYLE_FROM_ITSELF.remedy());
        }
        for style in self.meter.each(walked.order) {
            let Some((file, syntax)) = self.styles.get(style).map(|info| (info.file, info.syntax)) else { continue };
            let own = self.style_rows(file, &syntax.attributes);
            let (mut own_disabled, mut own_checked, mut own_active, mut own_hover, mut own_focus_visible, mut own_hint) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for part in self.meter.each(&syntax.parts) {
                if part.doubled {
                    if part.name.text == words::PLACEHOLDER {
                        own_hint = self.placeholder_rows(file, Within::Style, &part.attributes);
                    } else if words::STYLE_PARTS.contains(&part.name.text.as_str()) { // unmetered: a fixed list of words
                        let message = format!(
                            "`{}{}` is not a part of a style: write `{}{}` with one `{}`",
                            words::PART_MARK,
                            part.name.text,
                            words::COLON,
                            part.name.text,
                            words::COLON
                        );
                        self.refuse(file, part.name.span, ids::STYLE_PART, message, ids::STYLE_PART.remedy());
                    } else {
                        let message = format!(
                            "`{}{}` is not a part of a style: a style's one `{}` part is `{}{}`, its `{}`'s placeholder's color",
                            words::PART_MARK,
                            part.name.text,
                            words::PART_MARK,
                            words::PART_MARK,
                            words::PLACEHOLDER,
                            words::INPUT
                        );
                        self.refuse(file, part.name.span, ids::STYLE_PART, message, part_remedy(ids::STYLE_PART, &part.name.text));
                    }
                    continue;
                }
                if words::STYLE_PARTS.contains(&part.name.text.as_str()) { // unmetered: a fixed list of words
                    if part.name.text == words::ACTIVE {
                        own_active = self.active_rows(file, &part.attributes);
                    } else if part.name.text == words::app::HOVER {
                        own_hover = self.hover_rows(file, &part.attributes);
                    } else if part.name.text == words::app::FOCUS_VISIBLE {
                        own_focus_visible = self.focus_visible_rows(file, &part.attributes);
                    } else {
                        let rows = self.style_rows(file, &part.attributes);
                        if part.name.text == words::CHECKED {
                            own_checked = rows;
                        } else {
                            own_disabled = rows;
                        }
                    }
                    continue;
                }
                let message = format!(
                    "`{}` is not a part of a style: a style holds `{}{}`, its element's look while `{}` is true, `{}{}`, its look while `{}` is true, `{}{}`, its look while pressed, and `{}{}`, its `{}`'s placeholder's color",
                    part.name.text,
                    words::COLON,
                    words::DISABLED,
                    words::DISABLED,
                    words::COLON,
                    words::CHECKED,
                    words::CHECKED,
                    words::COLON,
                    words::ACTIVE,
                    words::PART_MARK,
                    words::PLACEHOLDER,
                    words::INPUT
                );
                self.refuse(file, part.name.span, ids::STYLE_PART, message, ids::STYLE_PART.remedy());
            }
            let base = edges.get(style).and_then(|out| out.first()).filter(|_| !looped.get(style).copied().unwrap_or(true)).map(|edge| edge.to);
            let (mut look, mut disabled, mut checked, mut active, mut hover, mut focus_visible) = match base.and_then(|base| self.styles.get(base)) {
                Some(info) => {
                    // A copy of the base's look: the product of the chain's
                    // length and its rows, paid for.
                    self.meter.charge(
                        info.look
                            .len()
                            .saturating_add(info.disabled.len())
                            .saturating_add(info.checked.len())
                            .saturating_add(info.active.len())
                            .saturating_add(info.hover.len())
                            .saturating_add(info.focus_visible.len()),
                    );
                    (
                        info.look.clone(),
                        info.disabled.clone(),
                        info.checked.clone(),
                        info.active.clone(),
                        info.hover.clone(),
                        info.focus_visible.clone(),
                    )
                }
                None => (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new()),
            };
            self.overlay(&mut look, own);
            // A `::placeholder`'s color is one more row of the look, which
            // only an `input` takes ([`Self::placed`]).
            self.overlay(&mut look, own_hint);
            self.overlay(&mut disabled, own_disabled);
            self.overlay(&mut checked, own_checked);
            self.overlay(&mut active, own_active);
            self.overlay(&mut hover, own_hover);
            self.overlay(&mut focus_visible, own_focus_visible);
            if let Some(info) = self.styles.get_mut(style) {
                info.look = look;
                info.disabled = disabled;
                info.checked = checked;
                info.active = active;
                info.hover = hover;
                info.focus_visible = focus_visible;
                info.base = base;
            }
        }
    }

    /// `rows` placed over `look`: each replaces the row of the same name,
    /// where it stands, or follows the rest.
    fn overlay(&self, look: &mut Vec<Row<'a>>, rows: Vec<Row<'a>>) {
        for row in self.meter.each(rows) {
            match self.meter.each(look.iter_mut()).find(|kept| kept.name == row.name) {
                Some(kept) => *kept = row,
                None => look.push(row),
            }
        }
    }

    /// The attributes of a style or its part, each checked: a property of
    /// the look, once, with a value it takes. Each property of sides is
    /// then placed as its four longhands ([`Self::rows_apart`]).
    fn style_rows(&mut self, file: usize, attributes: &'a [syn::Attribute]) -> Vec<Row<'a>> {
        let mut rows: Vec<Row<'a>> = Vec::new();
        let mut given: HashMap<&'a str, ()> = HashMap::new();
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if given.insert(name, ()).is_some() {
                let message = format!("`{name}` is given twice in this style");
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            let Some(takes) = self.style_property(file, &attribute.name) else { continue };
            if let Some(value) = self.look_value(file, Within::Style, name, takes, &attribute.value) {
                rows.push(Row { name, at: attribute.name.span, span: attribute.span, file, value });
            }
        }
        self.rows_apart(rows)
    }

    /// The attributes of a `::placeholder` block, in a style or under an
    /// `input`, each checked: its one `color`, placed as the placeholder's
    /// color ([`words::PLACEHOLDER_COLOR`]). Any other property is refused
    /// (`placeholder.property`).
    pub(super) fn placeholder_rows(&mut self, file: usize, within: Within, attributes: &'a [syn::Attribute]) -> Vec<Row<'a>> {
        let mut rows: Vec<Row<'a>> = Vec::new();
        let mut given = false;
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if name != words::COLOR_PROPERTY {
                let message = format!("`{name}` is not given in a `{}{}` block: it takes only `{}`", words::PART_MARK, words::PLACEHOLDER, words::COLOR_PROPERTY);
                self.refuse(file, attribute.name.span, ids::PLACEHOLDER_PROPERTY, message, ids::PLACEHOLDER_PROPERTY.remedy());
                continue;
            }
            if given {
                let message = format!("`{name}` is given twice in this `{}{}` block", words::PART_MARK, words::PLACEHOLDER);
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            given = true;
            let Some(takes) = words::takes(name) else { continue };
            if let Some(value) = self.look_value(file, within, name, takes, &attribute.value) {
                rows.push(Row { name: words::PLACEHOLDER_COLOR, at: attribute.name.span, span: attribute.span, file, value });
            }
        }
        rows
    }

    /// The attributes of a style's `:active` part, each checked: only
    /// `background-color`, `opacity` and `-primer-press-scale`
    /// ([`words::ACTIVE_PROPERTIES`]), placed on their internal
    /// `LayoutCssStyle` keys ([`words::ACTIVE_KEYS`]). Any other property is
    /// refused (`active.property`).
    fn active_rows(&mut self, file: usize, attributes: &'a [syn::Attribute]) -> Vec<Row<'a>> {
        let mut rows: Vec<Row<'a>> = Vec::new();
        let mut given: HashMap<&'a str, ()> = HashMap::new();
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if !words::ACTIVE_PROPERTIES.contains(&name) { // unmetered: a fixed list of three words
                let message = if name == words::SCALE {
                    format!(
                        "`{name}` is not given in a `{}{}` part: multiply the element's scale while pressed with `{}`, or use `background-color` or `opacity`",
                        words::COLON,
                        words::ACTIVE,
                        words::PRESS_SCALE
                    )
                } else {
                    format!(
                        "`{name}` is not given in a `{}{}` part: it takes only `background-color`, `opacity` and `{}`",
                        words::COLON,
                        words::ACTIVE,
                        words::PRESS_SCALE
                    )
                };
                self.refuse(file, attribute.name.span, ids::ACTIVE_PROPERTY, message, ids::ACTIVE_PROPERTY.remedy());
                continue;
            }
            if given.insert(name, ()).is_some() {
                let message = format!("`{name}` is given twice in this `{}{}` part", words::COLON, words::ACTIVE);
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            let (internal, value) = match name {
                "background-color" => (words::ACTIVE_BACKGROUND_COLOR, self.look_value(file, Within::Style, name, Takes::Color, &attribute.value)),
                "opacity" => (words::ACTIVE_OPACITY, self.look_value(file, Within::Style, name, Takes::Fraction, &attribute.value)),
                words::PRESS_SCALE => (words::ACTIVE_PRESS_SCALE, self.press_scale_value(file, &attribute.value)),
                _ => continue,
            };
            if let Some(value) = value {
                rows.push(Row { name: internal, at: attribute.name.span, span: attribute.span, file, value });
            }
        }
        rows
    }

    /// The attributes of a style's `:hover` part (`profile = "app"` only):
    /// `background-color`, `opacity`, `color`, and `border-color`.
    fn hover_rows(&mut self, file: usize, attributes: &'a [syn::Attribute]) -> Vec<Row<'a>> {
        let mut rows: Vec<Row<'a>> = Vec::new();
        let mut given: HashMap<&'a str, ()> = HashMap::new();
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if !words::app::HOVER_PROPERTIES.contains(&name) { // unmetered: four words
                let message = format!(
                    "`{name}` is not given in a `{}{}` part: it takes only `background-color`, `opacity`, `color` and `border-color`",
                    words::COLON,
                    words::app::HOVER,
                );
                self.refuse(file, attribute.name.span, ids::STYLE_PROPERTY, message, ids::STYLE_PROPERTY.remedy());
                continue;
            }
            if given.insert(name, ()).is_some() {
                let message = format!("`{name}` is given twice in this `{}{}` part", words::COLON, words::app::HOVER);
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            let (internal, value) = match name {
                "background-color" => (words::app::HOVER_BACKGROUND_COLOR, self.look_value(file, Within::Style, name, Takes::Color, &attribute.value)),
                "opacity" => (words::app::HOVER_OPACITY, self.look_value(file, Within::Style, name, Takes::Fraction, &attribute.value)),
                "color" => (words::app::HOVER_COLOR, self.look_value(file, Within::Style, name, Takes::Color, &attribute.value)),
                "border-color" => (words::app::HOVER_BORDER_COLOR, self.look_value(file, Within::Style, name, Takes::Color, &attribute.value)),
                _ => continue,
            };
            if let Some(value) = value {
                rows.push(Row { name: internal, at: attribute.name.span, span: attribute.span, file, value });
            }
        }
        rows
    }

    /// The attributes of a style's `:focus-visible` part (`profile = "app"` only):
    /// `outline-color` or `border-color`, mapped to the focus ring color.
    fn focus_visible_rows(&mut self, file: usize, attributes: &'a [syn::Attribute]) -> Vec<Row<'a>> {
        let mut rows: Vec<Row<'a>> = Vec::new();
        let mut given = false;
        for attribute in self.meter.each(attributes) {
            let name = attribute.name.text.as_str();
            if !words::app::FOCUS_VISIBLE_PROPERTIES.contains(&name) { // unmetered: two words
                let message = format!(
                    "`{name}` is not given in a `{}{}` part: it takes only `outline-color` or `border-color`",
                    words::COLON,
                    words::app::FOCUS_VISIBLE,
                );
                self.refuse(file, attribute.name.span, ids::STYLE_PROPERTY, message, ids::STYLE_PROPERTY.remedy());
                continue;
            }
            if given {
                let message = format!("focus ring color is given twice in this `{}{}` part", words::COLON, words::app::FOCUS_VISIBLE);
                self.refuse(file, attribute.name.span, ids::ATTRIBUTE_TWICE, message, ids::ATTRIBUTE_TWICE.remedy());
                continue;
            }
            given = true;
            if let Some(value) = self.look_value(file, Within::Style, name, Takes::Color, &attribute.value) {
                rows.push(Row { name: words::app::FOCUS_RING_COLOR, at: attribute.name.span, span: attribute.span, file, value });
            }
        }
        rows
    }

    /// A `-primer-press-scale` number inside `:active`: any finite number written
    /// bare; values past the kept limits ([`PRESS_SCALE_MIN`] to
    /// [`PRESS_SCALE_MAX`]) are held, never refused.
    fn press_scale_value(&mut self, file: usize, value: &'a syn::Expr) -> Option<Shown> {
        if let Some(Literal::Number(number)) = bare(value) {
            let held = kept(number)?.clamp(PRESS_SCALE_MIN, PRESS_SCALE_MAX);
            return Some(Shown::Fixed(Expr { span: value.span, ty: Ty::Number, kind: ExprKind::Number(held) }));
        }
        if let syn::ExprKind::Text(text) = &value.kind
            && let Some(number) = plain_number(text.trim())
        {
            let bare_text = spelled(number);
            let message = format!("`{}` takes a bare number, not quoted text: write `{}`", words::PRESS_SCALE, bare_text);
            let mut raised = Raised::new(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            raised.write = Some(Edit { at: value.span, text: bare_text });
            self.raise(raised);
            return None;
        }
        let message = format!("`{}` takes a number, as `{}=0.97`", words::PRESS_SCALE, words::PRESS_SCALE);
        self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
        None
    }

    /// The rows `rows` with each property of sides placed as its four
    /// longhands, in the order written. A longhand placed twice stays
    /// twice here: [`Self::overlay`] places the later over the earlier.
    fn rows_apart(&self, rows: Vec<Row<'a>>) -> Vec<Row<'a>> {
        let mut out: Vec<Row<'a>> = Vec::new();
        for row in self.meter.each(rows) {
            if row.name == "gap" {
                for axis in ["row-gap", "column-gap"] { // unmetered: two axes
                    self.meter.charge(axis.len());
                    out.push(Row { name: axis, at: row.at, span: row.span, file: row.file, value: row.value.clone() });
                }
                continue;
            }
            if row.name == words::OVERFLOW {
                for axis in ["overflow-x", "overflow-y"] { // unmetered: two axes
                    self.meter.charge(axis.len());
                    out.push(Row { name: axis, at: row.at, span: row.span, file: row.file, value: row.value.clone() });
                }
                continue;
            }
            let Some(longhands) = words::longhands(row.name) else {
                out.push(row);
                continue;
            };
            for (side, longhand) in (0u8..).zip(longhands) { // unmetered: four sides
                // A property of sides gives each side, so none is left out.
                let Some(value) = self.side_of(&row.value, side) else { continue };
                self.meter.charge(longhand.len());
                out.push(Row { name: longhand, at: row.at, span: row.span, file: row.file, value });
            }
        }
        out
    }

    /// What a property written in a style takes: one the look is written
    /// with, or refused by name (`style.property`), or not a style
    /// property at all (`style.unknown_property`).
    fn style_property(&mut self, file: usize, name: &'a syn::Name) -> Option<Takes> {
        let property = name.text.as_str();
        if let Some(takes) = words::takes(property) {
            return Some(takes);
        }
        if self.unwritten_property(file, name) {
            return None;
        }
        if words::TAG_ATTRIBUTES.contains(&property) { // unmetered: a fixed list of words
            let message = format!("`{property}` is an attribute of a tag, not a style property: it goes on the tag");
            self.refuse(file, name.span, ids::STYLE_UNKNOWN_PROPERTY, message, ids::STYLE_UNKNOWN_PROPERTY.remedy());
            return None;
        }
        let hint = match property {
            words::PLACEHOLDER_COLOR => format!(": color a placeholder with a `{}{}` part in the style", words::PART_MARK, words::PLACEHOLDER),
            words::PRESS_SCALE | words::ACTIVE_BACKGROUND_COLOR | words::ACTIVE_OPACITY | words::ACTIVE_PRESS_SCALE => {
                format!(": set the pressed look inside a style's `{}{}` part", words::COLON, words::ACTIVE)
            }
            "line-clamp" => format!(": cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"`", words::WHITE_SPACE, words::TEXT_OVERFLOW),
            _ if words::TRANSLATE_AXES.contains(&property) => words::translate_hint(), // unmetered: two words
            _ => String::new(),
        };
        let message = format!("`{property}` is not a style property{hint}");
        let pick = self.pick(property, |visit| {
            for (known, _) in words::LOOK { // unmetered: a fixed list of words, each charged by the visit
                visit(known, What::Word("a style property"));
            }
        });
        let fix = if property == "line-clamp" {
            Remedy::written(
                Written::LineClampStyle,
                format!("Cut a long line with `{}=\"nowrap\" {}=\"ellipsis\"`.", words::WHITE_SPACE, words::TEXT_OVERFLOW),
            )
        } else {
            ids::STYLE_UNKNOWN_PROPERTY.remedy()
        };
        self.not_in_set(file, name.span, name.span, ids::STYLE_UNKNOWN_PROPERTY, message, pick, fix, |_| None);
        None
    }

    /// Refuses a style property of the language the look is not written with
    /// (`style.property`), in a style or on a tag, and says whether it was
    /// one.
    pub(super) fn unwritten_property(&mut self, file: usize, name: &syn::Name) -> bool {
        let property = name.text.as_str();
        let longhand = words::TRANSITION_LONGHANDS.contains(&property); // unmetered: a fixed list of words
        let decoration_longhand = words::TEXT_DECORATION_LONGHANDS.contains(&property); // unmetered: a fixed list of words
        if !words::STYLE_PROPERTIES.contains(&property) && !longhand && !decoration_longhand { // unmetered: a fixed list of words
            return false;
        }
        let hint = match property {
            _ if longhand => format!(": write each transition whole in `{}`, as `{}=\"opacity 200ms ease-out\"`", words::TRANSITION, words::TRANSITION),
            "text-decoration-line" => format!(": write `{}` with `\"underline\"`, `\"line-through\"` or `\"none\"`", words::TEXT_DECORATION),
            "text-decoration-color" | "text-decoration-thickness" | "text-decoration-style" => {
                format!(": write `{}` alone; the line draws in the text's `color` with the font's own thickness", words::TEXT_DECORATION)
            }
            "border" => ": write a border with `border-width`, `border-style` and `border-color`".to_string(),
            "border-top" | "border-right" | "border-bottom" | "border-left" => {
                format!(": write that side with `{property}-width`, `{property}-style` and `{property}-color`")
            }
            "background" => format!(": write its color as `{}` and a gradient over it as `{}`", "background-color", words::BACKGROUND_IMAGE),
            "text-wrap" => format!(": keep a text on one line with `{}=\"nowrap\"`", words::WHITE_SPACE),
            _ => String::new(),
        };
        let message = format!("`{property}` is not among the properties a view's look is written with{hint}");
        self.refuse(file, name.span, ids::STYLE_PROPERTY, message, ids::STYLE_PROPERTY.remedy());
        true
    }

    /// The style named `name` in `file`: declared at its top, or brought
    /// in with `use`. Anything else is refused where it is written
    /// (`style.unknown`), but a name a refused line may have declared.
    pub(super) fn style_named(&mut self, file: usize, name: &str, at: Span) -> Option<usize> {
        let found = self.files.get(file).and_then(|info| info.scope.get(name).copied());
        match found {
            Some(Item::Style(style)) => {
                self.record_ref(
                    file,
                    at,
                    crate::refs::SymbolId::Style(style),
                    crate::refs::RefKind::StyleRef,
                    Some(name),
                );
                Some(style)
            }
            Some(Item::Broken) => None,
            Some(item) => {
                let message = format!("`{name}` is {}, and `{}=` and `{}` name a style", self.denotes(super::expr::Found::Item(item)), words::CLASS, words::FROM);
                self.refuse(file, at, ids::STYLE_UNKNOWN, message, ids::STYLE_UNKNOWN.remedy());
                None
            }
            None => {
                let lost = self.tops_lost || self.broken_tops.contains(name) || self.files.get(file).is_some_and(|info| info.lost || info.brings_broken);
                if lost {
                    return None;
                }
                let message = format!("no style is named `{name}` in this file");
                // The styles in reach, in the order declared: a walk of the
                // styles, never of the file's map.
                let in_reach: Vec<&'a str> = self
                    .meter
                    .each(self.styles.iter().enumerate())
                    .filter(|(style, info)| self.files.get(file).and_then(|scope| scope.scope.get(info.syntax.name.text.as_str())) == Some(&Item::Style(*style)))
                    .map(|(_, info)| info.syntax.name.text.as_str())
                    .collect();
                let pick = self.pick(name, |visit| {
                    for style in in_reach { // unmetered: charged by the visit
                        visit(style, What::Word("a style"));
                    }
                });
                self.not_in_set(file, at, at, ids::STYLE_UNKNOWN, message, pick, ids::STYLE_UNKNOWN.remedy(), |_| None);
                None
            }
        }
    }

    // ---- Values -----------------------------------------------------------

    /// The value `value` gives the style property `property`, which takes
    /// what `takes` says, written `within` a style or on a tag; `None`
    /// when it was refused. A number and `#` and its hex digits are
    /// written bare, and every other value written out in quotes: one
    /// written bare that reads as its quoted form does, a word the
    /// property takes, a token of the theme, a percent, a length in `rem`,
    /// `env(..)`, `calc(..)` or `light-dark(..)`, is refused with the edit
    /// that quotes it (`value.unquoted`). A bare word on a tag is first a
    /// name in reach, read as the view runs; one that names nothing is
    /// read as a word of the look ([`Self::bare_word`]), unless the
    /// property takes a number and another file declares it or it is
    /// spelled near a name in reach ([`Self::meant_a_name`]): then it is
    /// read as a name, and refused as one (`use.missing`, `name.unknown`).
    /// `none` is refused
    /// with what the property takes (`style.value`).
    pub(super) fn look_value(&mut self, file: usize, within: Within, property: &str, takes: Takes, value: &'a syn::Expr) -> Option<Shown> {
        // A gradient is written out in quotes, and read whole.
        if takes == Takes::Gradient {
            if let syn::ExprKind::Text(text) = &value.kind {
                return self.look_text(file, property, takes, text, TextAt::Written { quoted: value.span });
            }
            self.gradient_unquoted(file, value);
            return None;
        }
        if takes == Takes::Transition {
            return self.transition(file, value);
        }
        if matches!(takes, Takes::Filter | Takes::BackdropFilter) {
            if let syn::ExprKind::Text(text) = &value.kind {
                return self.look_text(file, property, takes, text, TextAt::Written { quoted: value.span });
            }
            if let Within::Tag(component) = within
                && self.literal_choice(component, value)
            {
                let mut cx = self.cx(Site::Component(component));
                return self.look_choice(file, &mut cx, component, property, takes, value);
            }
            if let Within::Tag(_) = within
                && !matches!(
                    &value.kind,
                    syn::ExprKind::None | syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::Color(_) | syn::ExprKind::Negative(_)
                )
                && !matches!(&value.kind, syn::ExprKind::Name(word) if self.unread_word(within, word))
            {
                self.wrong_value(file, property, takes, value.span, "a value worked out as the view runs");
                return None;
            }
            self.filter_unquoted(file, property, value);
            return None;
        }
        // A shadow is written out in quotes, or chosen between quoted shadows
        // on a tag.
        if takes == Takes::Shadow {
            if let syn::ExprKind::Text(text) = &value.kind {
                return self.look_text(file, property, takes, text, TextAt::Written { quoted: value.span });
            }
            if let Within::Tag(component) = within
                && self.literal_choice(component, value)
            {
                let mut cx = self.cx(Site::Component(component));
                return self.look_choice(file, &mut cx, component, property, takes, value);
            }
            if let Within::Tag(_) = within
                && !matches!(
                    &value.kind,
                    syn::ExprKind::None | syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::Color(_) | syn::ExprKind::Negative(_)
                )
                && !matches!(&value.kind, syn::ExprKind::Name(word) if self.unread_word(within, word))
            {
                self.wrong_value(file, property, takes, value.span, "a value worked out as the view runs");
                return None;
            }
            self.shadow_unquoted(file, value);
            return None;
        }
        if syn::is_length_form(value) {
            self.length_form(file, property, takes, value)?;
            self.look_unquoted(file, property, takes, value.span, Some(value));
            return None;
        }
        if syn::is_light_dark(value) {
            self.color_form(file, property, takes, value)?;
            self.look_unquoted(file, property, takes, value.span, Some(value));
            return None;
        }
        match (bare(value), &value.kind) {
            (_, syn::ExprKind::Text(name)) if takes == Takes::Family => return self.family(file, property, name, value.span),
            (_, syn::ExprKind::Text(name)) if takes == Takes::TextStyle && TextStyle::named(name).is_none() => {
                self.wrong_word(file, property, takes, NotMember::Quoted(name), value.span);
                return None;
            }
            (_, syn::ExprKind::Text(text)) => return self.look_text(file, property, takes, text, TextAt::Written { quoted: value.span }),
            (_, syn::ExprKind::None) => {
                if self.word_value(file, takes, words::NONE).is_some() {
                    self.look_unquoted(file, property, takes, value.span, Some(value));
                } else {
                    self.look_takes(file, property, takes, NotMember::Bare(words::NONE), value.span, None);
                }
                return None;
            }
            (Some(Literal::Word(word)), _) => {
                // On a property that takes a number, a word another file
                // declares or spelled near a name in reach is read as that
                // name meant.
                let numbered = !matches!(
                    takes,
                    Takes::Keyword(_)
                        | Takes::BorderStyles
                        | Takes::Color
                        | Takes::BorderColors
                        | Takes::TextStyle
                        | Takes::Family
                        | Takes::Gradient
                        | Takes::Shadow
                        | Takes::Filter
                        | Takes::BackdropFilter
                );
                if self.unread_word(within, word) {
                    let meant = match within {
                        Within::Tag(component) if numbered => self.meant_a_name(component, takes, word),
                        _ => false,
                    };
                    if !meant {
                        self.bare_word(file, property, takes, word, value.span);
                        return None;
                    }
                }
            }
            (Some(Literal::Percent(percent)), _) => {
                self.percent(file, property, takes, percent, value.span)?;
                self.look_unquoted(file, property, takes, value.span, Some(value));
                return None;
            }
            (Some(literal), _) => {
                if let Literal::Color(color) = literal {
                    self.meter.charge(color.len());
                }
                return self.literal(file, property, takes, literal, value.span);
            }
            (None, _) => {}
        }
        let Within::Tag(component) = within else {
            let message = format!("a style's values are written out, and `{property}` is given a value worked out here: write it out, as `{}`", example(takes));
            self.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            return None;
        };
        if self.literal_choice(component, value) {
            let mut cx = self.cx(Site::Component(component));
            return self.look_choice(file, &mut cx, component, property, takes, value);
        }
        // A text style is one of the phone's, named where the view is
        // written: each is its own read of the environment. A `translate`
        // or a `scale` is read whole where it is written ([`moved`]): the
        // machine has no reading of one length of `translate` or one size
        // of `scale` as two records. A turn worked out is turned into
        // radians where it is checked ([`in_radians`]).
        if matches!(takes, Takes::TextStyle | Takes::Translate | Takes::Scale) {
            self.wrong_value(file, property, takes, value.span, "a value worked out as the view runs");
            return None;
        }
        // On a tag, any other value is read as the view runs, or worked
        // out from what is written, and holds the type the property takes.
        let mut cx = self.cx(Site::Component(component));
        if matches!(takes, Takes::Color | Takes::BorderColors) {
            self.meter.charge(property.len());
            cx.given = Some(Given { property: property.to_string() });
        }
        let expr = self.expr(&mut cx, value, None);
        let want = if matches!(takes, Takes::Color | Takes::BorderColors | Takes::Keyword(_) | Takes::BorderStyles | Takes::Family) { Ty::Text } else { Ty::Number };
        if expr.ty != want && expr.ty != Ty::Refused {
            let shown = self.show(&expr.ty);
            let mut got = format!("{} `{shown}`", super::article(&shown));
            if takes == Takes::Angle && expr.ty == Ty::Text {
                got.push_str(&format!(": a turn worked out as the view runs is a number of degrees, as `{property}=(tilt * 2)`"));
            }
            self.wrong_value(file, property, takes, value.span, &got);
            return None;
        }
        if matches!(takes, Takes::Keyword(_) | Takes::BorderStyles) {
            if let Some(text) = self.constant_text(&expr) {
                return self.look_text(file, property, takes, &text, TextAt::WorkedOut { whole: value.span });
            }
            if matches!(expr.kind, ExprKind::Template(_)) {
                self.wrong_value(file, property, takes, value.span, "a text template");
                return None;
            }
        }
        let bound = self.not_written_out(&expr).is_some();
        let expr = if takes == Takes::Angle && expr.ty == Ty::Number { in_radians(expr) } else { expr };
        Some(if bound { Shown::Bound(expr) } else { Shown::Fixed(expr) })
    }

    /// The constant string of `expr` when it is written out as text or a
    /// template whose parts are all constant text; `None` otherwise.
    pub(super) fn constant_text(&self, expr: &Expr) -> Option<String> {
        self.meter.charge(1);
        match &expr.kind {
            ExprKind::Text(text) => {
                self.meter.charge(text.len());
                Some(text.clone())
            }
            ExprKind::Template(parts) => {
                let mut out = String::new();
                for part in self.meter.each(parts) {
                    match part {
                        crate::checked::Part::Text(text) => {
                            self.meter.charge(text.len());
                            out.push_str(text);
                        }
                        crate::checked::Part::Value(inner) => out.push_str(&self.constant_text(inner)?),
                    }
                }
                Some(out)
            }
            _ => None,
        }
    }

    /// Whether `value`, on a tag of `component`, chooses between values
    /// written out, `(on ? "ink" : "mist")`: each side quoted text, a
    /// number or a percent with a `-` before it or not, `#` and its hex
    /// digits, a length in `rem`, `env(..)`, `calc(..)` or
    /// `light-dark(..)`, a bare word that names nothing in reach, or
    /// another such choice. So a side written bare that a value takes in
    /// quotes is refused as it is written alone. The choice is as deep as
    /// it is written, which the reader bounds.
    fn literal_choice(&self, component: usize, value: &syn::Expr) -> bool {
        let syn::ExprKind::If { then, otherwise, .. } = &value.kind else { return false };
        [then, otherwise].into_iter().all(|side| { // unmetered: two sides, each charged
            self.meter.charge(1);
            if syn::is_length_form(side) || syn::is_light_dark(side) {
                return true;
            }
            match &side.kind {
                syn::ExprKind::Text(_) | syn::ExprKind::Number(_) | syn::ExprKind::Percent(_) | syn::ExprKind::Color(_) => true,
                syn::ExprKind::Negative(inner) => matches!(inner.kind, syn::ExprKind::Number(_) | syn::ExprKind::Percent(_)),
                syn::ExprKind::Name(word) => self.unread_word(Within::Tag(component), word),
                syn::ExprKind::If { .. } => self.literal_choice(component, side),
                _ => false,
            }
        })
    }

    /// A choice between values written out ([`Self::literal_choice`]) that
    /// a tag of `component` gives `property`: each side read as a value
    /// written alone is ([`Self::look_value`]), so a side the property does
    /// not take is refused where it is written, and the one value that
    /// chooses between them as the view runs ([`Shown::Chosen`]), as a
    /// choice of styles gives. `None` when a side was refused. A side that
    /// is a bare word another file declares or spelled near a name in
    /// reach, and no word the property takes, is read as a name and
    /// refused as one (`use.missing`, `name.unknown`). The
    /// choice is as deep as it is written, which the reader bounds.
    fn look_choice(&mut self, file: usize, cx: &mut Cx<'a>, component: usize, property: &str, takes: Takes, value: &'a syn::Expr) -> Option<Shown> {
        let syn::ExprKind::If { condition, then, otherwise } = &value.kind else {
            // A bare word here names nothing in reach ([`Self::literal_choice`]).
            if let syn::ExprKind::Name(word) = &value.kind
                && self.meant_a_name(component, takes, word)
            {
                self.expr(cx, value, None);
                return None;
            }
            return self.look_value(file, Within::Tag(component), property, takes, value);
        };
        let condition_expr = self.condition(cx, condition, Condition::Value);
        let then = self.look_choice(file, cx, component, property, takes, then);
        let otherwise = self.look_choice(file, cx, component, property, takes, otherwise);
        Some(self.when(&condition_expr, then?, otherwise?))
    }

    /// `light-dark(light, dark)` where a property takes `takes`: the color
    /// in light and the color in dark it gives ([`Self::light_dark`]).
    /// Where the property takes no color it is refused (`style.value`).
    pub(super) fn color_form(&mut self, file: usize, property: &str, takes: Takes, value: &syn::Expr) -> Option<Shown> {
        if !matches!(takes, Takes::Color | Takes::BorderColors) {
            self.wrong_value(file, property, takes, value.span, "a color");
            return None;
        }
        let (light, dark) = self.light_dark(file, value)?;
        Some(Shown::Color(Colors::new(light, dark)))
    }

    /// The color in light and the color in dark that `value` gives, a side
    /// of `light-dark(light, dark)` or the whole of one: `#` and its hex
    /// digits, a token of the theme, or another `light-dark()`, whose light
    /// side is taken in light and whose dark side in dark. Anything else is
    /// refused (`color.light_dark`).
    pub(super) fn light_dark(&mut self, file: usize, value: &syn::Expr) -> Option<(String, String)> {
        if let syn::ExprKind::Color(color) = &value.kind {
            self.meter.charge(color.len());
            return Some((color.clone(), color.clone()));
        }
        if let syn::ExprKind::Name(word) = &value.kind
            && let Some((_, token)) = self.visible_token(file, word.as_str())
        {
            self.meter.charge(word.len());
            let token = token.syntax;
            let light = token.light.text.clone();
            let dark = token.dark.as_ref().map_or_else(|| light.clone(), |dark| dark.text.clone());
            return Some((light, dark));
        }
        if let Some((light, dark)) = syn::light_dark(value) {
            let light = self.light_dark(file, light);
            let dark = self.light_dark(file, dark);
            return Some((light?.0, dark?.1));
        }
        let message = if syn::is_light_dark(value) {
            format!("`{}()` takes two colors, the light one first, each written by position", words::LIGHT_DARK)
        } else if let syn::ExprKind::Name(word) = &value.kind {
            format!("`{word}` is not a token of the theme: each side of `{}()` is a color, `#` and its hex digits, a token, or another `{}()`", words::LIGHT_DARK, words::LIGHT_DARK)
        } else {
            format!("each side of `{}()` is a color, `#` and its hex digits, a token of the theme, or another `{}()`", words::LIGHT_DARK, words::LIGHT_DARK)
        };
        self.refuse(file, value.span, ids::COLOR_LIGHT_DARK, message, ids::COLOR_LIGHT_DARK.remedy());
        None
    }

    /// A length the phone gives, or one worked out, for a property that
    /// takes `takes`: `env(safe-area-inset-top)`, a length in `rem`, or
    /// `calc()` over lengths and numbers ([`Checker::calc`]). One that
    /// reads no inset and no text size is worked out here and is the
    /// number it gives, read as that number written out is; one that reads
    /// either the machine works out as the view runs ([`Shown::Length`]).
    /// Where a property takes no length it is refused (`style.value`), and
    /// where it takes none below 0, so is one that reads no inset and is
    /// below 0 at every text size.
    fn length_form(&mut self, file: usize, property: &str, takes: Takes, value: &syn::Expr) -> Option<Shown> {
        if !matches!(takes, Takes::Length(_) | Takes::Points(_) | Takes::Sides(_) | Takes::BorderWidths | Takes::TextSize) {
            self.wrong_value(file, property, takes, value.span, "a length");
            return None;
        }
        let calc = self.calc(file, value)?;
        match calc.folded() {
            Some(points) => self.number(file, property, takes, points, value.span),
            None => {
                // The text size is above 0, so a length of it and of
                // points with neither part above 0 and one below is below
                // 0 at every text size.
                if let Takes::Length(Sign::AtLeastZero) | Takes::Points(Sign::AtLeastZero) | Takes::Sides(Sign::AtLeastZero) | Takes::BorderWidths | Takes::TextSize = takes
                    && let Some((rems, points)) = self.rems_and_points(&calc)
                    && rems <= 0.0
                    && points <= 0.0
                    && (rems < 0.0 || points < 0.0)
                {
                    self.wrong_value(file, property, takes, value.span, "a length below 0 at every text size");
                    return None;
                }
                Some(Shown::Length(Tree::new(calc)))
            }
        }
    }

    /// The length `calc` is when it reads no inset: `rems` of the text
    /// size and `points` more, at every text size, as `(rems, points)`.
    /// `None` when it reads an inset, or once the work is spent, and the
    /// check is then refused as `limit.work`. Walked a unit a node; the
    /// reader bounds how deep a tree goes, so the walk's stack is bounded.
    fn rems_and_points(&self, calc: &Calc) -> Option<(f64, f64)> {
        if !self.meter.charge(1) {
            return None;
        }
        Some(match calc {
            Calc::Points(points) => (0.0, *points),
            Calc::Rem(rems) => (*rems, 0.0),
            Calc::Inset(_)
            | Calc::Width
            | Calc::Height
            | Calc::KeyboardInsetHeight
            | Calc::BottomInset
            | Calc::StyleSize(_)
            | Calc::StyleWeight(_) => return None,
            Calc::Add(left, right) => {
                let ((left_rems, left_points), (right_rems, right_points)) = (self.rems_and_points(left)?, self.rems_and_points(right)?);
                (left_rems + right_rems, left_points + right_points)
            }
            Calc::Subtract(left, right) => {
                let ((left_rems, left_points), (right_rems, right_points)) = (self.rems_and_points(left)?, self.rems_and_points(right)?);
                (left_rems - right_rems, left_points - right_points)
            }
            Calc::Multiply(length, number) => {
                let (rems, points) = self.rems_and_points(length)?;
                (rems * number, points * number)
            }
            Calc::Divide(length, number) => {
                let (rems, points) = self.rems_and_points(length)?;
                (rems / number, points / number)
            }
        })
    }

    /// The length `value` is, inside `calc()` or the whole of one: a number
    /// of points, a number of `rem`, `env(..)`, `-` before a length,
    /// another `calc()`, two lengths added or taken one from the other, or
    /// a length times a number or divided by one other than 0. A percent
    /// is refused by name (`calc.percent`): a share of the parent is no
    /// length the machine can add to. Anything else is refused
    /// (`style.value`).
    fn calc(&mut self, file: usize, value: &syn::Expr) -> Option<Calc> {
        self.meter.charge(1);
        let refused = |this: &mut Self, message: String| {
            this.refuse(file, value.span, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            None
        };
        match &value.kind {
            syn::ExprKind::Number(points) => Some(Calc::Points(*points)),
            // Worked out in full, and held to what the scene stores
            // ([`held`]) only once whole: by `number()` when it folds to
            // points, else as the machine writes it.
            syn::ExprKind::Rem(rems) => Some(Calc::Rem(*rems)),
            syn::ExprKind::Negative(inner) => Some(match self.calc(file, inner)? {
                Calc::Points(points) => Calc::Points(-points),
                Calc::Rem(rems) => Calc::Rem(-rems),
                calc => Calc::Multiply(Box::new(calc), -1.0),
            }),
            syn::ExprKind::Percent(_) => {
                let message = format!("`{}()` adds lengths of points, and a percent is a share of the parent", words::CALC);
                self.refuse(file, value.span, ids::CALC_PERCENT, message, ids::CALC_PERCENT.remedy());
                None
            }
            syn::ExprKind::Binary { operator, left, right } => {
                let (left, right) = (self.calc(file, left), self.calc(file, right));
                let (left, right) = (left?, right?);
                let calc = match operator {
                    syn::Operator::Add => Some(Calc::Add(Box::new(left), Box::new(right))),
                    syn::Operator::Subtract => Some(Calc::Subtract(Box::new(left), Box::new(right))),
                    syn::Operator::Multiply => match (left.folded(), right.folded()) {
                        (_, Some(number)) => Some(Calc::Multiply(Box::new(left), number)),
                        (Some(number), None) => Some(Calc::Multiply(Box::new(right), number)),
                        (None, None) => refused(self, format!("`*` in `{}()` multiplies a length by a number, and both sides here are lengths the phone gives", words::CALC)),
                    },
                    syn::Operator::Divide => match right.folded() {
                        Some(number) if number != 0.0 => Some(Calc::Divide(Box::new(left), number)),
                        Some(_) => refused(self, format!("`/` in `{}()` divides by a number other than 0", words::CALC)),
                        None => refused(self, format!("`/` in `{}()` divides a length by a number, and what follows it is a length the phone gives", words::CALC)),
                    },
                    _ => refused(self, format!("`{}()` takes `+` and `-` between lengths, and `*` and `/` by a number", words::CALC)),
                }?;
                // What reads no inset and no text size is the number it
                // gives, as written, held in full until the whole is
                // known. A step past even an `f64` is the largest `f64` of
                // its sign, a number the plan holds; so no step is
                // infinite, and none is infinity less infinity.
                Some(match calc.folded() {
                    Some(points) => Calc::Points(points.clamp(f64::MIN, f64::MAX)),
                    None => calc,
                })
            }
            syn::ExprKind::Call { name, arguments } if name.text == words::CALC => match arguments.as_slice() {
                [argument] if argument.name.is_none() && argument.spread.is_none() => self.calc(file, &argument.value),
                _ => refused(self, format!("`{}()` takes one length, worked out from lengths and numbers", words::CALC)),
            },
            syn::ExprKind::Call { name, .. } if name.text == words::ENV => self.env(file, value),
            _ => refused(
                self,
                format!("inside `{}()` a length is a number of points, a number of `{}`, `{}(..)` or another `{}()`", words::CALC, words::REM, words::ENV, words::CALC),
            ),
        }
    }

    /// The length `env(name)` reads: one of the four safe-area insets, or
    /// `width` / `height`, written bare by position. Anything else is refused
    /// (`env.name`).
    fn env(&mut self, file: usize, value: &syn::Expr) -> Option<Calc> {
        let named = match &value.kind {
            syn::ExprKind::Call { arguments, .. } => match arguments.as_slice() {
                [argument] if argument.name.is_none() && argument.spread.is_none() => match &argument.value.kind {
                    syn::ExprKind::Name(name) => Some(name.as_str()),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        if let Some(name) = named {
            self.meter.charge(name.len());
            if let Some(inset) = Inset::named(name) {
                return Some(Calc::Inset(inset));
            }
            if name == words::ENV_WIDTH {
                return Some(Calc::Width);
            }
            if name == words::ENV_HEIGHT {
                return Some(Calc::Height);
            }
            if name == words::ENV_KEYBOARD_INSET_HEIGHT {
                return Some(Calc::KeyboardInsetHeight);
            }
            if name == words::ENV_BOTTOM_INSET {
                return Some(Calc::BottomInset);
            }
        }
        let message = match named {
            Some(name) => format!("`{name}` is not a length `{}()` gives", words::ENV),
            None => format!("`{}()` takes the name of a length such as `safe-area-inset-top`, `width`, or `height`, with no quotes of its own", words::ENV),
        };
        self.refuse(file, value.span, ids::ENV_NAME, message, ids::ENV_NAME.remedy());
        None
    }

    /// Whether a bare word on a tag names nothing the view reads, and
    /// nothing a line the reader refused may have declared.
    fn unread_word(&self, within: Within, word: &str) -> bool {
        let Within::Tag(component) = within else { return true };
        let cx = self.cx(Site::Component(component));
        matches!(self.find(&cx, word, super::expr::Space::Value), super::expr::Found::Nothing) && !self.refused_may_declare(&cx, word)
    }

    /// The one reading of a value written out, bare or as a part of quoted
    /// text: so `-10%` and `"-10%"` are taken or refused alike. A word
    /// here is a part of quoted text: one the property takes or a token
    /// where a color goes.
    fn literal(&mut self, file: usize, property: &str, takes: Takes, literal: Literal<'_>, at: Span) -> Option<Shown> {
        match literal {
            Literal::Number(number) => self.number(file, property, takes, number, at),
            Literal::Percent(percent) => self.percent(file, property, takes, percent, at),
            Literal::Color(color) => {
                if matches!(takes, Takes::Color | Takes::BorderColors) {
                    return Some(Shown::Color(Colors::one(color.to_string())));
                }
                self.wrong_value(file, property, takes, at, "a color");
                None
            }
            Literal::Word(word) => {
                let shown = self.word_value(file, takes, word);
                if let Some(Shown::Token(token_id)) = &shown {
                    self.record_quoted_ref(
                        file,
                        at,
                        crate::refs::SymbolId::ThemeToken(*token_id),
                        crate::refs::RefKind::Read,
                    );
                } else if shown.is_none() {
                    self.wrong_word(file, property, takes, NotMember::Quoted(word), at);
                }
                shown
            }
        }
    }

    /// A number written out, for a property that takes `takes`.
    pub(super) fn number(&mut self, file: usize, property: &str, takes: Takes, number: f64, at: Span) -> Option<Shown> {
        if !fits(takes, number) {
            let got = if matches!(takes, Takes::Color | Takes::BorderColors | Takes::Keyword(_) | Takes::BorderStyles | Takes::Family | Takes::TextStyle) {
                "a number".to_string()
            } else {
                format!("`{}`", spelled(number))
            };
            self.wrong_value(file, property, takes, at, &got);
            return None;
        }
        if let Some(moved) = moved(takes, &[number], at) {
            return Some(moved);
        }
        if property == "z-index" && number.fract() != 0.0 {
            let message = format!("`z-index` takes a whole number, and `{}` is fractional", spelled(number));
            self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            return None;
        }
        let number = kept(number)?;
        let number = if takes == Takes::Fraction { number.clamp(0.0, 1.0) } else { number };
        Some(Shown::Fixed(Expr { span: at, ty: Ty::Number, kind: ExprKind::Number(number) }))
    }

    /// A percent written out, for a property that takes `takes`: a
    /// length's, below 0 only where the length goes below it.
    fn percent(&mut self, file: usize, property: &str, takes: Takes, percent: f64, at: Span) -> Option<Shown> {
        match takes {
            Takes::Length(sign) | Takes::Sides(sign) if signed(sign, percent) => Some(Shown::Percent(percent)),
            // A share of the whole, as CSS reads an opacity: `40%` is 0.4.
            Takes::Fraction => Some(Shown::Fixed(Expr { span: at, ty: Ty::Number, kind: ExprKind::Number((percent / 100.0).clamp(0.0, 1.0)) })),
            // A share of the element's size, as CSS reads a `scale`.
            Takes::Scale => moved(takes, &[percent / 100.0], at),
            Takes::Length(_) | Takes::Sides(_) => {
                self.wrong_value(file, property, takes, at, &format!("`{}{}`", spelled(percent), primer_plan::property::words::PERCENT));
                None
            }
            _ => {
                self.wrong_value(file, property, takes, at, "a percent");
                None
            }
        }
    }

    /// A word a property takes: one of its words, or a token of the theme
    /// where a color goes. A weight takes no word: it is its number.
    pub(super) fn word_value(&self, file: usize, takes: Takes, word: &str) -> Option<Shown> {
        self.meter.charge(word.len());
        match takes {
            Takes::Keyword(known) if known.contains(&word) => Some(Shown::Keyword(word.to_string())), // unmetered: a fixed list of words
            Takes::BorderStyles if words::BORDER_STYLES.contains(&word) => Some(Shown::Keyword(word.to_string())), // unmetered: a fixed list of words
            Takes::Color | Takes::BorderColors => self.visible_token(file, word).map(|(token, _)| Shown::Token(TokenId(token))),
            // A text style's name, which `font` gives as the style's size
            // and weight ([`Checker::text_style`]).
            Takes::TextStyle => TextStyle::named(word).map(|_| Shown::Keyword(word.to_string())),
            // A size of a text style, a read of the environment.
            Takes::TextSize => TextStyle::named(word).map(|style| Shown::Length(Tree::new(Calc::StyleSize(style)))),
            _ => None,
        }
    }

    /// A value of the look written as quoted text, the one reading of it on
    /// a tag, in a style and in a part of either: the parts of the text,
    /// split at the spaces outside brackets, each read as the reader reads
    /// it bare ([`Self::look_part`]), so `"-10%"` and the parts of
    /// `"24 -10%"` are taken or refused alike. A property of sides takes
    /// one to four parts, and any other one. A number alone is written
    /// bare, and in quotes is refused with the edit to it bare
    /// (`style.value`). Sides all written out are the sides they are
    /// ([`Shown::Sides`]); where one reads the safe area or the text size,
    /// each is held on its own ([`Shown::Apart`]). `from` says where the
    /// text comes from ([`TextAt`]). Text worked out is refused at its
    /// whole place, with its kind's general fix and no edit: nothing in it
    /// is written. Text written in quotes with an escape is not written as
    /// it reads ([`syn::quoted_as_written`]): what is refused inside it is
    /// held at the whole quoted value, with no edit, since no place inside
    /// the text is where it is written. In text written as it reads, an
    /// edit of a place inside it, as the reader's of a part, is offered
    /// only when the source with the edit made there reads as the
    /// property ([`Self::edit_reads`]); otherwise the refusal keeps its
    /// kind's general fix.
    pub(super) fn look_text(&mut self, file: usize, property: &str, takes: Takes, text: &str, from: TextAt) -> Option<Shown> {
        let (TextAt::Written { quoted: at } | TextAt::WorkedOut { whole: at }) = from;
        let worked_out = matches!(from, TextAt::WorkedOut { .. });
        let before = self.refusals.len();
        let edits_off = self.edits_off;
        self.edits_off = edits_off || worked_out;
        let shown = self.look_text_read(file, property, takes, text, at);
        self.edits_off = edits_off;
        let raised = self.refusals.len();
        if raised == before {
            return shown;
        }
        // Whether a place inside the text is that place in the source,
        // asked only of text something inside was refused in.
        let inside = !worked_out && self.written_at(file, at).is_some_and(|written| syn::quoted_as_written(written, text));
        for index in before..raised { // unmetered: the refusals just raised, each charged where it was raised
            let Some(found) = self.refusals.get_mut(index) else { continue };
            if worked_out {
                found.at = at;
                found.write = None;
                found.fix = found.kind.remedy();
                continue;
            }
            if !inside {
                if found.at != at {
                    found.at = at;
                    found.write = None;
                }
                continue;
            }
            if found.write.as_ref().is_none_or(|edit| edit.at == at) {
                continue;
            }
            let (Some(edit), kind) = (found.write.take(), found.kind) else { continue };
            // A trial reading raises past `raised` and drops what it
            // raised, so `index` still names this refusal.
            let reads = self.edit_reads(file, property, takes, at, &edit);
            if let Some(found) = self.refusals.get_mut(index) {
                if reads {
                    found.write = Some(edit);
                } else {
                    found.fix = kind.remedy();
                }
            }
        }
        shown
    }

    /// Whether `edit`, of a place inside quoted text written at `quoted`
    /// as it reads, gives a value `property`, which takes `takes`, takes:
    /// the edit made to the source there, and what that source then
    /// writes read back as the property ([`Self::reads_back`]), so the edit
    /// removes its refusal and writes a value the property takes. Never in
    /// a reading that offers no edit.
    fn edit_reads(&mut self, file: usize, property: &str, takes: Takes, quoted: Span, edit: &Edit) -> bool {
        if self.edits_off {
            return false;
        }
        let Some(edited) = self.written_at(file, quoted).and_then(|written| edited_source(written, quoted, edit)) else { return false };
        let read = crate::expr::Cursor::of(&edited, quoted.start).and_then(|mut cursor| {
            let value = cursor.expression()?;
            cursor.finish()?;
            Ok(value)
        });
        match read.map(|value| value.kind) {
            Ok(syn::ExprKind::Text(text)) => self.reads_back(file, quoted, Reading::Quoted { property, takes, text: &text }),
            _ => false,
        }
    }

    /// The reading of [`Self::look_text`], which places what it refuses as
    /// if the text were written as it reads.
    fn look_text_read(&mut self, file: usize, property: &str, takes: Takes, text: &str, at: Span) -> Option<Shown> {
        self.meter.charge(text.len());
        if takes == Takes::Gradient {
            return self.gradient(file, text, at);
        }
        if takes == Takes::Shadow {
            return self.shadow(file, text, at);
        }
        if takes == Takes::Filter {
            return self.filter(file, text, at);
        }
        if takes == Takes::BackdropFilter {
            return self.backdrop_filter(file, text, at);
        }
        if property == words::BORDER_RADIUS && has_elliptical_slash(text) {
            let message = format!(
                "`{property}` takes one to four corner radii (top-left, top-right, bottom-right, bottom-left), with no `/` elliptical pair: write one length per corner, such as `{property}=\"16 16 0 0\"`"
            );
            self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            return None;
        }
        let parts = bracketed_parts(text);
        let many = parts.len() > 1;
        let moves = matches!(takes, Takes::Translate | Takes::Scale | Takes::Angle);
        let sided = matches!(takes, Takes::Sides(_) | Takes::BorderWidths | Takes::BorderColors | Takes::BorderStyles);
        if many && self.in_frame && matches!(takes, Takes::BorderWidths | Takes::BorderColors) {
            let side = if takes == Takes::BorderWidths { "border-top-width=2" } else { "border-top-color=#ff0000" };
            let message = format!("`{property}` in a frame keys one value across all four sides, and this has {} parts: key each side instead, as `{side}`", parts.len());
            self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
            return None;
        }
        if parts.is_empty() || parts.len() > 4 || (many && !sided && !moves) {
            let got = if parts.is_empty() { "nothing".to_string() } else { format!("{} parts", parts.len()) };
            self.wrong_value(file, property, takes, at, &got);
            return None;
        }
        // A number alone is written bare: one in quotes the property takes
        // is refused with the edit to it bare.
        if let [(_, part)] = parts.as_slice()
            && let Some(number) = plain_number(part)
        {
            self.number(file, property, takes, number, at)?;
            self.quoted_number(file, property, takes, text, number, at);
            return None;
        }
        if moves {
            let parts: Vec<&str> = parts.iter().map(|(_, part)| *part).collect(); // unmetered: at most four parts, charged above
            return self.quoted_move(file, property, takes, &parts, at);
        }
        let mut shown = Vec::with_capacity(parts.len()); // unmetered: at most four parts, charged above
        let mut refused = false;
        for &(offset, part) in &parts { // unmetered: as above
            match self.look_part(file, property, takes, (offset, part), at) {
                Some(side) => shown.push(side),
                None => refused = true,
            }
        }
        if refused {
            return None;
        }
        if !many {
            return shown.pop();
        }
        // Sides all written out are the sides they are with no brackets.
        if matches!(takes, Takes::Sides(_) | Takes::BorderWidths) {
            let fixed: Option<Vec<Length>> = shown
                .iter() // unmetered: at most four parts
                .map(|side| match side {
                    Shown::Percent(percent) => Some(Length::Percent(*percent)),
                    Shown::Fixed(Expr { kind: ExprKind::Number(points), .. }) => Some(Length::Points(*points)),
                    _ => None,
                })
                .collect();
            if let Some(sides) = fixed {
                return Some(Shown::Sides(sides));
            }
        }
        Some(Shown::Apart(shown))
    }

    /// The quoted parts of a `translate`, a `scale` or a `rotate`: one or
    /// two numbers of points, one or two numbers or percents, or one angle
    /// as CSS writes it ([`super::svg::angle_in`]), its number read as the
    /// look reads one, read whole ([`moved`]).
    fn quoted_move(&mut self, file: usize, property: &str, takes: Takes, parts: &[&str], at: Span) -> Option<Shown> {
        let most = if takes == Takes::Angle { 1 } else { 2 };
        if parts.is_empty() || parts.len() > most {
            let got = if parts.is_empty() { "nothing".to_string() } else { format!("{} parts", parts.len()) };
            self.wrong_value(file, property, takes, at, &got);
            return None;
        }
        let mut numbers = Vec::with_capacity(parts.len()); // unmetered: two parts at most
        for part in parts { // unmetered: as above
            let number = match (takes, written(part)) {
                (Takes::Angle, _) => super::svg::angle_in(part, plain_number),
                (_, Literal::Number(number)) => Some(number),
                (Takes::Scale, Literal::Percent(percent)) => Some(percent / 100.0),
                (_, Literal::Percent(_)) => {
                    self.wrong_value(file, property, takes, at, "a percent");
                    return None;
                }
                _ => None,
            };
            let Some(number) = number else {
                self.wrong_value(file, property, takes, at, &format!("`{part}`"));
                return None;
            };
            numbers.push(number);
        }
        moved(takes, &numbers, at)
    }

    /// One part of a value written as quoted text, `offset` characters into
    /// the text at `at`, read as it is written bare: a number, a percent,
    /// `#` and its hex digits or a word by the one reading of a value
    /// written out ([`Self::literal`]); a length in `rem`, `env(..)` or
    /// `calc(..)` by [`Self::length_form`]; `light-dark(..)` by
    /// [`Self::color_form`]. Where a length goes, a number with a unit of
    /// CSS that means a point is that number of points, so `"12px"` is
    /// `12`; elsewhere it is a word the property does not take, so
    /// `flex="1px"` is refused (`style.value`), with the edit to `1` when
    /// the property takes that number bare. A number with a unit
    /// that is a share of a font's size is refused as it is bare
    /// (`number.into_word`).
    fn look_part(&mut self, file: usize, property: &str, takes: Takes, (offset, part): (usize, &str), at: Span) -> Option<Shown> {
        // Only where a length goes: elsewhere a unit is no part of the
        // value, which is refused as the property refuses any word, with
        // the edit to the bare number where the property takes it. A
        // property that takes no length takes one part, the whole text.
        if let Some(points) = in_points(part) {
            if matches!(takes, Takes::Length(_) | Takes::Points(_) | Takes::Sides(_) | Takes::BorderWidths | Takes::TextSize) {
                return self.literal(file, property, takes, written(points), at);
            }
            if let Some(number) = plain_number(points)
                && fits(takes, number)
            {
                let write = self.look_edit(file, at, Reading::Bare { property, takes, number });
                self.look_takes(file, property, takes, NotMember::Quoted(part), at, write);
                return None;
            }
        }
        if !(part.contains(words::OPEN) || rem_part(part) || in_font_units(part)) {
            return self.literal(file, property, takes, written(part), at);
        }
        // Where the part starts: past the quote and the characters before
        // it.
        let column = at.start.column.saturating_add(1).saturating_add(u32::try_from(offset).unwrap_or(u32::MAX));
        let read = crate::expr::Cursor::of(part, syn::Pos::new(at.start.line, column)).and_then(|mut cursor| {
            let value = cursor.expression()?;
            cursor.finish()?;
            Ok(value)
        });
        match read {
            Ok(value) if syn::is_length_form(&value) => self.length_form(file, property, takes, &value),
            Ok(value) if syn::is_light_dark(&value) => self.color_form(file, property, takes, &value),
            Err(refused) if refused.id == ids::NUMBER_INTO_WORD.id => {
                self.raise(super::from_reader(file, *refused));
                None
            }
            _ if matches!(takes, Takes::Length(_) | Takes::Points(_) | Takes::Sides(_) | Takes::BorderWidths | Takes::TextSize) => {
                let message = format!(
                    "each part of `{property}`'s quoted value is a length as it is written bare, a number, a percent, a number of `{}`, `{}(..)` or `{}(..)`, and `{part}` is none of them",
                    words::REM,
                    words::ENV,
                    words::CALC
                );
                self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
                None
            }
            _ => self.literal(file, property, takes, written(part), at),
        }
    }

    /// The attributes `attributes`, an element's own or a use's, with each
    /// property of sides placed as its four longhands instead (`padding` as
    /// `padding-top`, `padding-right`, ...), each side a value of its own:
    /// written out, or worked out as the view runs. Each stands where the
    /// property stood. A longhand placed twice is the later one, as a
    /// later declaration in CSS replaces an earlier one.
    pub(super) fn apart(&self, attributes: Vec<AttributeDecl>) -> Vec<AttributeDecl> {
        let mut out: Vec<AttributeDecl> = Vec::new();
        for attribute in self.meter.each(attributes) {
            if attribute.name.text == "gap" {
                for axis in ["row-gap", "column-gap"] { // unmetered: two axes
                    self.meter.charge(axis.len());
                    out.retain(|placed| placed.name.text != axis); // unmetered: one a property the table holds, each given once
                    let name = syn::Name { text: axis.to_string(), span: attribute.name.span };
                    out.push(AttributeDecl {
                        span: attribute.span,
                        name,
                        value: attribute.value.clone(),
                        from: attribute.from,
                        disabled: attribute.disabled.clone(),
                        lines: attribute.lines,
                    });
                }
                continue;
            }
            if attribute.name.text == words::OVERFLOW {
                for axis in ["overflow-x", "overflow-y"] { // unmetered: two axes
                    self.meter.charge(axis.len());
                    out.retain(|placed| placed.name.text != axis); // unmetered: one a property the table holds, each given once
                    let name = syn::Name { text: axis.to_string(), span: attribute.name.span };
                    out.push(AttributeDecl {
                        span: attribute.span,
                        name,
                        value: attribute.value.clone(),
                        from: attribute.from,
                        disabled: attribute.disabled.clone(),
                        lines: attribute.lines,
                    });
                }
                continue;
            }
            let Some(longhands) = words::longhands(&attribute.name.text) else {
                out.retain(|placed| placed.name.text != attribute.name.text); // unmetered: one a property the table holds, each given once
                out.push(attribute);
                continue;
            };
            for (side, longhand) in (0u8..).zip(longhands) { // unmetered: four sides
                // A property of sides gives each side, so none is left out.
                let Some(value) = self.side_of(&attribute.value, side) else { continue };
                let disabled = match &attribute.disabled {
                    Some(disabled) => match self.side_of(disabled, side) {
                        Some(disabled) => Some(disabled),
                        None => continue,
                    },
                    None => None,
                };
                self.meter.charge(longhand.len());
                out.retain(|placed| placed.name.text != longhand); // unmetered: one a property the table holds, each given once
                let name = syn::Name { text: longhand.to_string(), span: attribute.name.span };
                out.push(AttributeDecl { span: attribute.span, name, value, from: attribute.from, disabled, lines: attribute.lines });
            }
        }
        out
    }

    /// The value `rows` give `name`.
    fn row_given(&self, rows: &[Row<'a>], name: &str) -> Option<Shown> {
        self.row_of(rows, name).map(|row| row.value.clone())
    }

    /// The row of `rows` that gives `name`.
    fn row_of<'r>(&self, rows: &'r [Row<'a>], name: &str) -> Option<&'r Row<'a>> {
        self.meter.each(rows).find(|row| row.name == name)
    }

    /// Whether `rows` give `name` a value.
    fn gives(&self, rows: &[Row<'a>], name: &str) -> bool {
        self.meter.each(rows).any(|row| row.name == name)
    }

    /// Whether a bare word on a tag of `component`, which names nothing in
    /// reach, is read as a name meant: it is no word the property takes,
    /// no weight's word, no font's name and no token of a refused line, and
    /// another file declares it, so read as a name it is refused with the
    /// `use` it lacks (`use.missing`), or it is spelled near a name in
    /// reach, so it is refused with the name it was meant to be
    /// (`name.unknown`). A word the property takes is that word, whatever
    /// another file declares.
    fn meant_a_name(&mut self, component: usize, takes: Takes, word: &str) -> bool {
        let file = self.site_file(Site::Component(component));
        if takes == Takes::Family || self.word_value(file, takes, word).is_some() {
            return false;
        }
        if matches!(takes, Takes::Color | Takes::BorderColors) && (self.tops_lost || self.broken_tops.contains(word)) {
            return false;
        }
        if let Takes::Weight(_) = takes
            && primer_plan::property::words::WEIGHT_WORDS.iter().any(|(known, _)| *known == word) // unmetered: a fixed list of two words
        {
            return false;
        }
        let cx = self.cx(Site::Component(component));
        self.lacks_a_use(&cx, word) || self.near_a_read(&cx, word)
    }

    /// A bare word `word` that names nothing in reach, written at `at` as
    /// the value of `property`, which takes `takes`. One the property
    /// takes, a token of the theme where a color goes and a font of the
    /// Experience where `font-family` goes are refused with the edit that
    /// quotes it (`value.unquoted`); a font's name that is no font of the
    /// Experience is refused as one (`font.unknown`); any other word as a
    /// word the property does not take ([`Self::wrong_word`]). Where a
    /// color goes, a word may be a token of a theme whose line, or the
    /// token's own, the reader refused: that is refused there. A refused
    /// line whose names could not all be read may have been that token.
    fn bare_word(&mut self, file: usize, property: &str, takes: Takes, word: &str, at: Span) {
        if matches!(takes, Takes::Color | Takes::BorderColors) && (self.tops_lost || self.broken_tops.contains(word)) {
            return;
        }
        if takes == Takes::Family {
            self.meter.charge(word.len());
            if self.font_names.contains_key(word) {
                self.look_unquoted(file, property, takes, at, None);
            } else {
                self.unknown_font(file, property, word, at);
            }
            return;
        }
        if self.word_value(file, takes, word).is_some() {
            self.look_unquoted(file, property, takes, at, None);
            return;
        }
        self.wrong_word(file, property, takes, NotMember::Bare(word), at);
    }

    /// Refuses a word, bare or a quoted part, that `property` does not
    /// take. A weight's word is refused with the edit to its number
    /// (`style.value`). Where a property takes words, a text style or a
    /// token of the theme, it is none of them (`enum.not_member`), with
    /// the edit to the one spelled near it, when one is and the word is
    /// the whole value; a font of the Experience named where a text style
    /// goes is refused with where a font is named. Anything else is a
    /// value of another kind than the property takes (`style.value`).
    fn wrong_word(&mut self, file: usize, property: &str, takes: Takes, written: NotMember<'_>, at: Span) {
        let (NotMember::Bare(word) | NotMember::Quoted(word) | NotMember::Compared(word)) = written;
        if matches!(takes, Takes::Color | Takes::BorderColors) && (self.tops_lost || self.broken_tops.contains(word)) {
            return;
        }
        // CSS's `visibility: collapse` takes the element out of the
        // layout, which an `if` does.
        if property == words::VISIBILITY && word == words::COLLAPSE {
            let message = format!(
                "`{}` is `visible` or `hidden`, and either way the element keeps its place; `{}` takes it out of the layout, which an `{}` does",
                words::VISIBILITY,
                words::COLLAPSE,
                words::IF
            );
            self.refuse(file, at, ids::VISIBILITY_COLLAPSE, message, ids::VISIBILITY_COLLAPSE.remedy());
            return;
        }
        // CSS's `overflow: scroll` and `overflow: auto` make a scroll container,
        // which Nux writes with a `scroll` element.
        if property == words::OVERFLOW && words::OVERFLOW_SCROLL_WORDS.contains(&word) { // unmetered: two words
            let message = format!(
                "`{}` is `visible` or `hidden` and never scrolls; `{word}` scrolls in CSS, which a `scroll` element does",
                words::OVERFLOW
            );
            self.refuse(file, at, ids::OVERFLOW_SCROLL, message, ids::OVERFLOW_SCROLL.remedy());
            return;
        }
        if let Takes::Weight(_) = takes
            && let Some(&(_, weight)) = primer_plan::property::words::WEIGHT_WORDS.iter().find(|(known, _)| *known == word) // unmetered: a fixed list of two words
        {
            self.weight_word(file, property, takes, written, weight, at);
            return;
        }
        match takes {
            Takes::Family => self.unknown_font(file, property, word, at),
            Takes::TextStyle if self.font_names.contains_key(word) => self.style_not_family(file, property, written, at),
            Takes::Color | Takes::BorderColors if !self.theme_visible_in(file) || self.tokens.is_empty() => self.look_takes(file, property, takes, written, at, None),
            Takes::Keyword(_) | Takes::BorderStyles | Takes::Color | Takes::BorderColors | Takes::TextStyle | Takes::TextSize => {
                self.look_not_member(file, property, takes, written, at)
            }
            _ => self.look_takes(file, property, takes, written, at, None),
        }
    }

    /// `value.unquoted` at `at`: a value of the look `property` takes,
    /// written there bare, that it takes in quotes, which takes `takes`;
    /// `value` is what was read there, when it was read as a value. The
    /// edit quotes it as it is written in quotes ([`as_quoted`]), when it
    /// reads so ([`Self::look_edit`]).
    pub(super) fn look_unquoted(&mut self, file: usize, property: &str, takes: Takes, at: Span, value: Option<&syn::Expr>) {
        let written = self.written_at(file, at).unwrap_or_default();
        let text = as_quoted(value, written);
        self.unquoted(file, property, at, Reading::Quoted { property, takes, text: &text });
    }

    /// `value.unquoted` at `value`: a frame's curve, `ease-out` or
    /// `cubic-bezier(…)` with its numbers, written there bare, which
    /// `animation-timing-function=` takes in quotes. The edit quotes it as
    /// it is written, when it reads so as a curve ([`Self::look_edit`]).
    pub(super) fn curve_unquoted(&mut self, file: usize, value: &syn::Expr) {
        let written = self.written_at(file, value.span).unwrap_or_default();
        let text = as_quoted(Some(value), written);
        self.unquoted(file, words::TIMING_FUNCTION, value.span, Reading::Curve(&text));
    }

    /// `value.unquoted` at `at`: a value of `property`, written there bare,
    /// that it takes in quotes: of the look, a frame's curve or a
    /// drawing's part. The message, the fix and the edit each value
    /// written bare is refused with; the edit writes what `reading` reads,
    /// when it reads so ([`Self::look_edit`]).
    pub(super) fn unquoted(&mut self, file: usize, property: &str, at: Span, reading: Reading<'_>) {
        let written = self.written_at(file, at).unwrap_or_default();
        self.meter.charge(property.len());
        let message = format!("`{property}` takes this value in quotes, and `{written}` is written bare");
        let write = if written.is_empty() { None } else { self.look_edit(file, at, reading) };
        let fix = match &write {
            Some(edit) => Remedy::written(Written::LookUnquoted, format!("Write `{property}={}`.", edit.text)),
            None => ids::VALUE_UNQUOTED.remedy(),
        };
        self.raise(Raised { write, ..Raised::new(file, at, ids::VALUE_UNQUOTED, message, fix) });
    }

    /// The edit at `at` that writes what `reading` reads, quoted text in
    /// quotes and a number bare, offered only when the reader that reads
    /// it once it is in place takes it: it is read there as the checker
    /// reads that value, and what that reading refuses is dropped. `None`
    /// when the reading refuses it, when the text has no quoted form, when
    /// the number has no spelling the reader reads, or once the work is
    /// spent; the refusal then keeps its kind's general fix. None in a
    /// reading that offers no edit ([`Checker::edits_off`]). The one place
    /// a refusal of the look makes an edit that writes a value. What an
    /// edit offered promises: it removes the refusal it is given with and
    /// never makes a wrong program. It does not promise the program then
    /// compiles: another mistake, elsewhere or one the edit lets the
    /// checker read, is refused as it is.
    fn look_edit(&mut self, file: usize, at: Span, reading: Reading<'_>) -> Option<Edit> {
        if self.edits_off {
            return None;
        }
        let written = match reading {
            Reading::Quoted { text, .. } | Reading::Token(text) | Reading::Curve(text) | Reading::Part { text, .. } => words::quoted(text)?,
            // A number the reader reads is written in digits, with no
            // exponent.
            Reading::Bare { number, .. } => (number.abs() < 1e21).then(|| spelled(number))?,
        };
        self.reads_back(file, at, reading).then_some(Edit { at, text: written })
    }

    /// Whether what `reading` reads, written at `at`, is taken by the
    /// reader that reads it there, with nothing refused and work left: the
    /// read-back each edit of a value of the look passes before it is
    /// offered ([`Self::look_edit`], [`Self::edit_reads`]), so the edit
    /// removes its refusal and writes a value the property takes. It reads
    /// the value alone, not the program around it. What the
    /// reading refuses is dropped. The reading is a trial: it offers no
    /// edit and reads none back ([`Checker::edits_off`]), so it starts no
    /// other reading.
    pub(super) fn reads_back(&mut self, file: usize, at: Span, reading: Reading<'_>) -> bool {
        if let Reading::Quoted { text, .. } | Reading::Token(text) | Reading::Curve(text) | Reading::Part { text, .. } = reading
            && words::quoted(text).is_none()
        {
            return false;
        }
        let before = self.refusals.len();
        let edits_off = std::mem::replace(&mut self.edits_off, true);
        // The reading of a value of the look in quotes ([`Self::look_value`]),
        // of a number written bare, of a token's quoted value and of a
        // frame's quoted curve ([`Self::curve`]). A frame's value is one
        // value when the file compiles as well ([`Self::varies`]). The
        // text is not yet written at `at`.
        let taken = match reading {
            Reading::Quoted { property, takes, text } => match takes {
                Takes::Family => self.family(file, property, text, at).is_some(),
                Takes::TextStyle if TextStyle::named(text).is_none() => false,
                _ => self.look_text(file, property, takes, text, TextAt::WorkedOut { whole: at }).is_some_and(|shown| !self.in_frame || self.varies(&shown).is_none()),
            },
            Reading::Bare { property, takes, number } => self.number(file, property, takes, number, at).is_some(),
            Reading::Token(text) => crate::read::token_text_reads(text),
            Reading::Curve(text) => self.curve(file, text, at).is_some(),
            Reading::Part { name, text, root } => self.part_reads(file, at, name, text, root),
        };
        self.edits_off = edits_off;
        let refused = self.refusals.len() > before;
        self.refusals.truncate(before);
        taken && !refused && !self.meter.out()
    }

    /// `enum.not_member` at `at`: what is `written` there is none of the
    /// words `property` takes, which takes `takes`: its words, the
    /// phone's text styles or the tokens of the theme. The message lists
    /// every one; with one spelled near what is written, the edit writes
    /// it, quoted, and otherwise the fix names the first. A word of more
    /// than [`MAX_NAME_BYTES`] bytes is spelled near nothing.
    fn look_not_member(&mut self, file: usize, property: &str, takes: Takes, written: NotMember<'_>, at: Span) {
        let (NotMember::Bare(word) | NotMember::Quoted(word) | NotMember::Compared(word)) = written;
        self.meter.charge(word.len());
        let known: Vec<&'a str> = match takes {
            Takes::Keyword(known) => known.to_vec(), // unmetered: a fixed list of a property's words
            Takes::BorderStyles => words::BORDER_STYLES.to_vec(), // unmetered: a fixed list of four words
            Takes::Color | Takes::BorderColors => {
                if self.theme_visible_in(file) {
                    self.meter.each(&self.tokens).map(|info| info.syntax.name.text.as_str()).collect()
                } else {
                    Vec::new()
                }
            }
            _ => words::TEXT_STYLES.to_vec(), // unmetered: the fixed list of the phone's text styles
        };
        let quoted: Vec<String> = self.meter.each(&known).map(|known| words::quoted(known).unwrap_or_default()).collect();
        let listed = match quoted.split_last() {
            None => String::new(),
            Some((last, [])) => last.clone(),
            Some((last, before)) => format!("{} and {last}", before.join(", ")), // unmetered: each charged as it is quoted
        };
        let shown = match written {
            NotMember::Bare(_) => word.to_string(),
            NotMember::Quoted(_) | NotMember::Compared(_) => words::quoted(word).unwrap_or_default(),
        };
        let taken = match takes {
            Takes::Color | Takes::BorderColors => format!("`{}` and its hex digits, or a token of the theme in quotes, one of {listed}", words::COLOR),
            Takes::TextSize => format!("a number of points, or one of the phone's text styles in quotes, {listed}"),
            _ => format!("one of {listed}, in quotes"),
        };
        let message = format!("`{property}` is {taken}, and `{shown}` is none of them");
        let judged = word.len() <= MAX_NAME_BYTES;
        let mut close = self.meter.each(&known).filter(|known| judged && super::near::near(word, known));
        let near = match (close.next(), close.next()) {
            (Some(one), None) => Some(*one),
            _ => None,
        };
        let write = near.and_then(|near| self.look_edit(file, at, Reading::Quoted { property, takes, text: near }));
        let said = match (&write, near, known.first().and_then(|first| words::quoted(first))) {
            (Some(edit), _, _) => Some(format!("Write `{property}={}`.", edit.text)),
            (None, None, Some(first)) => Some(format!("Write one of them, such as `{property}={first}`.")),
            // A word near it that the edit could not write.
            (None, Some(_), _) | (None, None, None) => None,
        };
        let fix = said.map_or_else(|| ids::ENUM_NOT_MEMBER.remedy(), |said| Remedy::written(Written::LookNotMember, said));
        self.raise(Raised { write, ..Raised::new(file, at, ids::ENUM_NOT_MEMBER, message, fix) });
    }

    /// `style.value` at `at`: a word where `property` takes no word, or
    /// `none`. The message says what it takes; for a word written bare,
    /// so does the fix, and for one in quotes the fix is the kind's.
    /// `write` is the edit, when the caller has one.
    fn look_takes(&mut self, file: usize, property: &str, takes: Takes, written: NotMember<'_>, at: Span, write: Option<Edit>) {
        let (NotMember::Bare(word) | NotMember::Quoted(word) | NotMember::Compared(word)) = written;
        self.meter.charge(word.len());
        let taken = what(takes);
        let message = format!("`{property}` takes {taken}, and `{word}` is none of them");
        let fix = match written {
            NotMember::Bare(_) => Remedy::written(Written::LookTakes, format!("Give `{property}` {taken}.")),
            NotMember::Quoted(_) | NotMember::Compared(_) => ids::STYLE_VALUE.remedy(),
        };
        self.raise(Raised { write, ..Raised::new(file, at, ids::STYLE_VALUE, message, fix) });
    }

    /// `style.value` at `at`: a weight's word, bare or quoted, where a
    /// weight is its number, `weight`, and `property` takes `takes`. The
    /// edit writes the number when the reader takes it so
    /// ([`Self::look_edit`]).
    fn weight_word(&mut self, file: usize, property: &str, takes: Takes, written: NotMember<'_>, weight: f64, at: Span) {
        let (NotMember::Bare(word) | NotMember::Quoted(word) | NotMember::Compared(word)) = written;
        self.meter.charge(word.len());
        let shown = match written {
            NotMember::Bare(_) => word.to_string(),
            NotMember::Quoted(_) | NotMember::Compared(_) => words::quoted(word).unwrap_or_default(),
        };
        let message = format!("`{property}` takes a number from 1 to 1000, and `{shown}` is written as its number, `{}`", spelled(weight));
        let write = self.look_edit(file, at, Reading::Bare { property, takes, number: weight });
        let fix = match &write {
            Some(edit) => Remedy::written(Written::WeightWord, format!("Write `{property}={}`.", edit.text)),
            None => ids::STYLE_VALUE.remedy(),
        };
        self.raise(Raised { write, ..Raised::new(file, at, ids::STYLE_VALUE, message, fix) });
    }

    /// `style.value` at `at`: `text`, a number alone in quotes, `number`,
    /// that `property`, which takes `takes`, takes bare. The edit writes it
    /// bare, as a number is written, when the reader takes it so
    /// ([`Self::look_edit`]).
    fn quoted_number(&mut self, file: usize, property: &str, takes: Takes, text: &str, number: f64, at: Span) {
        self.meter.charge(text.len());
        let quoted = words::quoted(text).unwrap_or_default();
        let message = format!("`{property}` takes a number bare, and `{quoted}` is written in quotes");
        let write = self.look_edit(file, at, Reading::Bare { property, takes, number });
        let fix = match &write {
            Some(edit) => Remedy::written(Written::QuotedNumber, format!("Write `{property}={}`.", edit.text)),
            None => ids::STYLE_VALUE.remedy(),
        };
        self.raise(Raised { write, ..Raised::new(file, at, ids::STYLE_VALUE, message, fix) });
    }

    /// Refuses `name`, a font of the Experience, where `font` takes one of
    /// the phone's text styles: a text draws in a font of the Experience
    /// by its `font-family` (`enum.not_member`).
    fn style_not_family(&mut self, file: usize, property: &str, written: NotMember<'_>, at: Span) {
        let (NotMember::Bare(name) | NotMember::Quoted(name) | NotMember::Compared(name)) = written;
        self.meter.charge(name.len());
        let shown = match written {
            NotMember::Bare(_) => name.to_string(),
            NotMember::Quoted(_) | NotMember::Compared(_) => words::quoted(name).unwrap_or_default(),
        };
        let quoted = words::quoted(name).unwrap_or_default();
        let message = format!(
            "`{property}` takes one of the phone's text styles, such as `{}title1{0}`, and `{shown}` is none of them: to draw this text in the font {quoted}, write `{}={quoted}`",
            words::QUOTE,
            words::FONT_FAMILY
        );
        self.refuse(file, at, ids::ENUM_NOT_MEMBER, message, ids::ENUM_NOT_MEMBER.remedy());
    }

    /// Refuses a value of another kind than a property takes: `got` says
    /// what it is.
    pub(super) fn wrong_value(&mut self, file: usize, property: &str, takes: Takes, at: Span, got: &str) {
        let message = format!("`{property}` takes {}, and this is {got}", what(takes));
        self.refuse(file, at, ids::STYLE_VALUE, message, ids::STYLE_VALUE.remedy());
    }

    // ---- Classes ----------------------------------------------------------

    /// What `class=` names: a style, written bare, or `(c ? A : B)`, each
    /// side a style or another choice. Anything else is refused
    /// (`class.not_style`).
    pub(super) fn choice(&mut self, component: usize, file: usize, value: &'a syn::Expr) -> Option<Choice> {
        match &value.kind {
            syn::ExprKind::Name(name) => self.style_named(file, name, value.span).map(Choice::Style),
            syn::ExprKind::If { condition, then, otherwise } => {
                let mut cx = self.cx(Site::Component(component));
                let condition = self.condition(&mut cx, condition, Condition::Value);
                let then = self.choice(component, file, then);
                let otherwise = self.choice(component, file, otherwise);
                Some(Choice::If { condition, then: Box::new(then?), otherwise: Box::new(otherwise?) })
            }
            syn::ExprKind::Text(text) => {
                // A style's name in quotes: the same name, bare.
                let named = self.files.get(file).and_then(|info| info.scope.get(text.as_str())).is_some_and(|item| matches!(item, Item::Style(_)));
                let message = format!("`{}` takes a style's name written bare, and this is quoted text", words::CLASS);
                let write = named.then(|| Edit { at: value.span, text: text.clone() });
                self.raise(Raised { write, ..Raised::new(file, value.span, ids::CLASS_NOT_STYLE, message, ids::CLASS_NOT_STYLE.remedy()) });
                None
            }
            _ => {
                let message = format!("`{}` takes a style's name, or `(… {} A {} B)` to choose one of two", words::CLASS, words::OPTIONAL, words::COLON);
                self.refuse(file, value.span, ids::CLASS_NOT_STYLE, message, ids::CLASS_NOT_STYLE.remedy());
                None
            }
        }
    }

    /// The attributes an element holds: those of the style `choice` gives
    /// first, in the style's order, each its own does not give, then its
    /// own in the order written. With `disabled`, each attribute its
    /// style's `:disabled` part gives holds that look too
    /// ([`AttributeDecl::disabled`]); its own value stands where the part
    /// gives nothing. With `checked`, the element's `checked=`, each
    /// attribute its style's `:checked` part gives is that look while
    /// `checked` holds and its own otherwise, one value that chooses
    /// ([`Shown::Chosen`]), so each property still has one value. Where
    /// both parts give a property, `:disabled` wins: it is folded over the
    /// value `:checked` gave, so a checked control that is disabled looks
    /// disabled, as a later rule of the same weight wins in CSS.
    ///
    /// A property of sides is placed as its four longhands first, in the
    /// element's own attributes ([`Self::apart`]) as in every style and
    /// part it takes ([`Self::rows_apart`]): each longhand is then worked
    /// out here as any property is, with its own value and each part's and
    /// choice's.
    /// Whether any style in `choice` carries an `:active` part.
    pub(super) fn has_active_part(&self, choice: &Choice) -> bool {
        let mut leaves = Vec::new();
        leaves_of(choice, &mut leaves);
        self.meter.each(&leaves).any(|&style| self.styles.get(style).is_some_and(|info| !info.active.is_empty()))
    }

    pub(super) fn placed(&self, choice: Option<&Choice>, own: Vec<AttributeDecl>, disabled: bool, checked: Option<&Expr>, hint: Option<bool>, pressable: bool) -> Vec<AttributeDecl> {
        let mut leaves: Vec<usize> = Vec::new();
        if let Some(choice) = choice {
            leaves_of(choice, &mut leaves);
        }
        // Each style taken, and each it starts from, is taken, and with
        // its `::placeholder` coloring something when an `input` with a
        // `placeholder=` takes it.
        for &style in self.meter.each(&leaves) {
            let mut at = Some(style);
            while let Some(info) = at.and_then(|at| self.styles.get(at)) {
                if !self.meter.charge(1) || (info.taken.get() && (hint != Some(true) || info.hinted.get())) {
                    break;
                }
                info.taken.set(true);
                info.hinted.set(info.hinted.get() || hint == Some(true));
                at = info.base;
            }
        }
        let own = self.apart(own);
        let Some(choice) = choice else { return own };
        // Every property the styles give, each once, in the order met: its
        // name, where the name is written and where the row is.
        let mut names: Vec<(&'a str, Span, Span)> = Vec::new();
        let mut seen: HashMap<&'a str, ()> = HashMap::new();
        for &style in self.meter.each(&leaves) {
            let Some(info) = self.styles.get(style) else { continue };
            let checked_rows = info.checked.iter().filter(|_| checked.is_some()); // unmetered: charged by the loop below
            let active_rows = info.active.iter().filter(|_| pressable); // unmetered: charged by the loop below
            // unmetered: each iterator feeds the metered loop below
            let style_rows = info.look.iter().chain(info.disabled.iter()).chain(checked_rows).chain(active_rows).chain(info.hover.iter()).chain(info.focus_visible.iter());
            for row in self.meter.each(style_rows) {
                // A placeholder's color does nothing on an element that is
                // no `input`, or on an `input` with no `placeholder=`, as
                // `:checked` does nothing on one with no `checked`.
                if row.name == words::PLACEHOLDER_COLOR && hint != Some(true) {
                    continue;
                }
                if seen.insert(row.name, ()).is_none() {
                    names.push((row.name, row.at, row.span));
                }
            }
        }
        let in_part = |name: &str, part: Part| {
            self.meter.each(&leaves).any(|&style| self.styles.get(style).is_some_and(|info| self.gives(part.rows(info), name)))
        };
        let owned = |name: &str| self.meter.each(own.iter()).find(|attribute| attribute.name.text == name);
        let mut out: Vec<AttributeDecl> = Vec::new();
        for (name, at, span) in self.meter.each(names) {
            if words::ACTIVE_KEYS.contains(&name) { // unmetered: three words
                let active = self.chosen(choice, name, Part::Active, None);
                if active.0 == Shown::Unset {
                    continue;
                }
                self.meter.charge(name.len());
                let lines = StyleLines { value: active.1, ..StyleLines::default() };
                let name = syn::Name { text: name.to_string(), span: at };
                out.push(AttributeDecl { span, name, value: active.0, from: AttributeFrom::Style, disabled: None, lines });
                continue;
            }
            if words::app::HOVER_KEYS.contains(&name) { // unmetered: four words
                let hover = self.chosen(choice, name, Part::Hover, None);
                if hover.0 == Shown::Unset {
                    continue;
                }
                self.meter.charge(name.len());
                let lines = StyleLines { value: hover.1, ..StyleLines::default() };
                let name = syn::Name { text: name.to_string(), span: at };
                out.push(AttributeDecl { span, name, value: hover.0, from: AttributeFrom::Style, disabled: None, lines });
                continue;
            }
            if name == words::app::FOCUS_RING_COLOR {
                let focus = self.chosen(choice, name, Part::FocusVisible, None);
                if focus.0 == Shown::Unset {
                    continue;
                }
                self.meter.charge(name.len());
                let lines = StyleLines { value: focus.1, ..StyleLines::default() };
                let name = syn::Name { text: name.to_string(), span: at };
                out.push(AttributeDecl { span, name, value: focus.0, from: AttributeFrom::Style, disabled: None, lines });
                continue;
            }
            if owned(name).is_some() {
                continue;
            }
            // Each value comes with the line of a style it shows.
            let look = self.chosen(choice, name, Part::Look, None);
            let in_checked = in_part(name, Part::Checked);
            let checked_part = checked
                .filter(|_| in_checked)
                .map(|condition| (condition, self.chosen(choice, name, Part::Checked, Some((&look.0, look.1)))));
            let value = match &checked_part {
                Some((condition, then)) => self.when_part(condition, then.clone(), look.clone()),
                None => look.clone(),
            };
            let enabled = (!self.same(&value.0, &look.0)).then_some((&value.0, value.1));
            let in_disabled = disabled && in_part(name, Part::Disabled);
            let part = in_disabled.then(|| self.chosen(choice, name, Part::Disabled, enabled));
            // A property only a part gives shows the element's default
            // while the part does not hold. (`Unset` holds no tree, so `==`
            // tells it from a length by kind alone.)
            if look.0 == Shown::Unset && !in_disabled && !(checked.is_some() && in_checked) {
                continue;
            }
            self.meter.charge(name.len());
            let can_check = checked.is_some_and(|condition| in_checked && can_hold(condition));
            let checked_line = can_check.then(|| checked_part.as_ref().and_then(|(_, then)| then.1)).flatten();
            let lines = StyleLines {
                value: value.1,
                disabled: part.as_ref().and_then(|part| part.1),
                checked: can_check,
                base: look.1,
                checked_line,
            };
            let name = syn::Name { text: name.to_string(), span: at };
            out.push(AttributeDecl { span, name, value: value.0, from: AttributeFrom::Style, disabled: part.map(|part| part.0), lines });
        }
        for mut attribute in self.meter.each(own) {
            let mut part_hit = false;
            if let Some(condition) = checked.filter(|_| in_part(&attribute.name.text, Part::Checked)) {
                part_hit = true;
                let can_check = can_hold(condition);
                attribute.lines.checked = can_check;
                let own = (attribute.value.clone(), attribute.lines.value);
                let then = self.chosen(choice, &attribute.name.text, Part::Checked, Some((&own.0, own.1)));
                if can_check {
                    attribute.lines.checked_line = then.1;
                }
                (attribute.value, attribute.lines.value) = self.when_part(condition, then, own);
            }
            if disabled && in_part(&attribute.name.text, Part::Disabled) {
                part_hit = true;
                let (part, line) = self.chosen(choice, &attribute.name.text, Part::Disabled, Some((&attribute.value, attribute.lines.value)));
                (attribute.disabled, attribute.lines.disabled) = (Some(part), line);
            }
            if part_hit {
                attribute.lines.base = self.chosen(choice, &attribute.name.text, Part::Look, None).1;
            }
            out.push(attribute);
        }
        out
    }

    /// Resolves border attributes on an element once styles, parts and own
    /// attributes are placed:
    /// 1. Any side whose `border-*-style` is or may be `"none"` holds its
    ///    `border-*-width` at 0 while `"none"`, as CSS computes border width.
    /// 2. Any four-part border or corner group (`border-width`,
    ///    `border-color`, `border-style`, `border-radius`) whose four
    ///    longhands carry identical values, parts and origins collapses
    ///    back to its shorthand, keeping uniform borders and corners
    ///    single-binding and single-stroke, unless the element's
    ///    `transition=` names one of its longhands individually.
    pub(super) fn borders_resolved(&self, disabled: Option<&Shown>, attributes: &mut Vec<AttributeDecl>) {
        resolve_borders_and_shorthands(self.meter, disabled, attributes);
    }

    /// Whether a `border-*-style`'s value may be `"none"`.
    pub(super) fn style_may_be_none(&self, shown: &Shown) -> bool {
        style_may_be_none_with(self.meter, shown)
    }

    /// When `class=` chooses between styles where only some set `:active`
    /// `background-color`, fill each unset branch from the element's resolved
    /// resting `background-color` (including its `:checked` and `:disabled`
    /// parts, or unset `#00000000` when none) so switching away from the
    /// `:active` style leaves the pressed box visually unchanged.
    pub(super) fn active_bg_chosen(&self, attributes: &mut [AttributeDecl]) {
        let Some(active_at) = self.meter.each(attributes.iter()).position(|attribute| attribute.name.text == words::ACTIVE_BACKGROUND_COLOR) else { return };
        let Some(raw) = attributes.get(active_at).map(|attribute| attribute.value.clone()) else { return };
        if !holds_unset(self.meter, &raw) {
            return;
        }
        let resting = self
            .meter
            .each(attributes.iter())
            .find(|attribute| attribute.name.text == "background-color")
            .map(|attribute| (attribute.value.clone(), attribute.disabled.clone()));
        let (resting_value, resting_disabled) = resting.unwrap_or((Shown::Unset, None));
        let (value, _, _) = self.filled((&raw, None), (&resting_value, None));
        let disabled = resting_disabled.and_then(|part| {
            let (filled, _, _) = self.filled((&raw, None), (&part, None));
            (!self.same(&filled, &value)).then_some(filled)
        });
        if let Some(active_bg) = attributes.get_mut(active_at) {
            active_bg.value = value;
            active_bg.disabled = disabled;
        }
    }

    /// Mirror of [`Self::active_bg_chosen`] for app-profile `:hover` color
    /// overrides: when `class=` chooses between styles where only some set a
    /// `:hover` color, fill unset branches from the element's resting color so
    /// switching away from the hover style never substitutes transparent black.
    pub(super) fn hover_colors_chosen(&self, attributes: &mut [AttributeDecl]) {
        // unmetered: fixed list of three color pairs
        for (hover_key, rest_key) in [
            (words::app::HOVER_BACKGROUND_COLOR, "background-color"),
            (words::app::HOVER_COLOR, "color"),
            (words::app::HOVER_BORDER_COLOR, "border-color"),
        ] {
            let Some(hover_at) = self.meter.each(attributes.iter()).position(|a| a.name.text == hover_key) else {
                continue;
            };
            let Some(raw) = attributes.get(hover_at).map(|a| a.value.clone()) else { continue };
            if !holds_unset(self.meter, &raw) {
                continue;
            }
            let resting = self
                .meter
                .each(attributes.iter())
                .find(|a| a.name.text == rest_key)
                .map(|a| (a.value.clone(), a.disabled.clone()));
            let (resting_value, resting_disabled) = resting.unwrap_or((Shown::Unset, None));
            let (value, _, _) = self.filled((&raw, None), (&resting_value, None));
            let disabled = resting_disabled.and_then(|part| {
                let (filled, _, _) = self.filled((&raw, None), (&part, None));
                (!self.same(&filled, &value)).then_some(filled)
            });
            if let Some(slot) = attributes.get_mut(hover_at) {
                slot.value = value;
                slot.disabled = disabled;
            }
        }
    }

    /// An `input`'s placeholder's color where its `class=` chooses: each
    /// side whose style gives no `::placeholder` shows its text color at a
    /// third, written out as a constant. Its text color is its own `color`
    /// (`own`), else its style's, or its style's `:disabled` color while a
    /// `disabled=` written out as `true` holds; a side that gives none
    /// keeps the color above it, which [`Self::placeholders`] checks and
    /// the scene fades. A side whose text color is worked out as the view
    /// runs is refused at the `class=` (`placeholder.chosen`). A choice
    /// that names a style the reader left incomplete concludes nothing:
    /// the hint leaves the element, and nothing is refused.
    pub(super) fn hint_chosen(&mut self, file: usize, choice: &Choice, own: Option<&Shown>, disabled: Option<&Shown>, at: Option<Span>, attributes: &mut Vec<AttributeDecl>) {
        // unmetered: an element's attributes, each read once
        let Some(index) = attributes.iter().position(|attribute| attribute.name.text == words::PLACEHOLDER_COLOR) else { return };
        let mut named = Vec::new();
        leaves_of(choice, &mut named);
        // unmetered: the styles one `class=` names, which the reader bounds
        if named.iter().any(|style| self.styles.get(*style).is_some_and(|info| self.incomplete(info.file, info.syntax.span))) {
            attributes.remove(index);
            return;
        }
        let Some(hint) = attributes.get_mut(index) else { return };
        if !holds_unset(self.meter, &hint.value) {
            return;
        }
        match self.hint_of(choice, own, disabled) {
            Some(value) => hint.value = value,
            None => {
                let Some(at) = at else { return };
                let message = format!(
                    "this `{}=` chooses a style with no `{}{}`, and its text color there is worked out as the view runs",
                    words::CLASS,
                    words::PART_MARK,
                    words::PLACEHOLDER
                );
                self.refuse(file, at, ids::PLACEHOLDER_CHOSEN, message, ids::PLACEHOLDER_CHOSEN.remedy());
            }
        }
    }

    /// The placeholder's color `choice` gives, as [`Self::hint_chosen`]
    /// says: `None` where a side's text color is worked out. The choice is
    /// as deep as `class=` is written, which the reader bounds.
    fn hint_of(&self, choice: &Choice, own: Option<&Shown>, disabled: Option<&Shown>) -> Option<Shown> {
        match choice {
            Choice::Style(style) => {
                let Some(info) = self.styles.get(*style) else { return Some(Shown::Unset) };
                if let Some(given) = self.row_given(&info.look, words::PLACEHOLDER_COLOR) {
                    return Some(given);
                }
                let look = own.cloned().or_else(|| self.row_given(&info.look, words::COLOR_PROPERTY));
                let color = match (self.row_given(&info.disabled, words::COLOR_PROPERTY), disabled) {
                    (Some(part), Some(Shown::Fixed(expr))) => match expr.kind {
                        ExprKind::Boolean(true) => Some(part),
                        ExprKind::Boolean(false) => look,
                        _ => return None,
                    },
                    (Some(_), Some(_)) => return None,
                    _ => look,
                };
                match color {
                    None => Some(Shown::Unset),
                    Some(color) => self.faded(&color),
                }
            }
            Choice::If { condition, then, otherwise } => {
                let then = self.hint_of(then, own, disabled)?;
                let otherwise = self.hint_of(otherwise, own, disabled)?;
                if self.same(&then, &otherwise) {
                    return Some(then);
                }
                // The condition, copied once for the placeholder.
                self.meter.charge(1);
                Some(Shown::Chosen { condition: condition.clone(), then: Box::new(then), otherwise: Box::new(otherwise) })
            }
        }
    }

    /// `color`, written out, at a third of its alpha in each scheme
    /// ([`crate::emit::scene::faded_written`]): `None` for a color worked
    /// out as the view runs.
    fn faded(&self, color: &Shown) -> Option<Shown> {
        let (light, dark) = match color {
            Shown::Color(colors) => (colors.light.as_str(), colors.dark.as_deref()),
            Shown::Token(token) => {
                let token = self.tokens.get(token.0)?.syntax;
                (token.light.text.as_str(), token.dark.as_ref().map(|dark| dark.text.as_str()))
            }
            _ => return None,
        };
        self.meter.charge(light.len().saturating_add(dark.map_or(0, str::len)));
        let light = crate::emit::scene::faded_written(light)?;
        Some(Shown::Color(match dark {
            Some(dark) => Colors::new(light, crate::emit::scene::faded_written(dark)?),
            None => Colors::one(light),
        }))
    }

    /// [`Self::when`] for a part of a style, `then` while its state holds
    /// (`condition`) and `otherwise` while it does not, each with the line
    /// of a style it shows, and so is what it gives ([`chosen_line`]).
    fn when_part(&self, condition: &Expr, then: (Shown, Option<StyleLine>), otherwise: (Shown, Option<StyleLine>)) -> (Shown, Option<StyleLine>) {
        let line = chosen_line(condition, then.1, otherwise.1);
        (self.when(condition, then.0, otherwise.0), line)
    }

    /// `then` while `condition` holds and `otherwise` while it does not:
    /// the one value where they agree or the condition is written out, and
    /// otherwise a value that chooses.
    pub(super) fn when(&self, condition: &Expr, then: Shown, otherwise: Shown) -> Shown {
        match condition.kind {
            _ if self.same(&then, &otherwise) => then,
            ExprKind::Boolean(true) => then,
            ExprKind::Boolean(false) => otherwise,
            _ => {
                // The condition, copied once for each property it chooses.
                self.meter.charge(1);
                Shown::Chosen { condition: condition.clone(), then: Box::new(then), otherwise: Box::new(otherwise) }
            }
        }
    }

    /// The value `choice` gives `name`: its look's (`Part::Look`), or a
    /// part's, where the part gives it, and otherwise what the element
    /// shows outside the part (`own`: its own value, or what holds where
    /// the part does not, or else the style's look). Where the two sides of
    /// a choice agree, the one value; where they do not, a value that
    /// chooses too. The choice is as deep as `class=` is written, which the
    /// reader bounds. Each value comes with the line of a style it shows
    /// (`own`'s too): the row's that gives it, and for a choice the line
    /// [`chosen_line`] gives, none where it chooses as the view runs.
    fn chosen(&self, choice: &Choice, name: &str, part: Part, own: Option<(&Shown, Option<StyleLine>)>) -> (Shown, Option<StyleLine>) {
        match choice {
            Choice::Style(style) => {
                let Some(info) = self.styles.get(*style) else { return (Shown::Unset, None) };
                let find = |rows: &[Row<'a>]| self.row_of(rows, name).map(|row| (row.value.clone(), Some(row.line())));
                let look = || find(&info.look);
                let own = || own.map(|(value, line)| (value.clone(), line));
                let found = match part {
                    Part::Look => look(),
                    Part::Disabled | Part::Checked => find(part.rows(info)).or_else(own).or_else(look),
                    Part::Active | Part::Hover | Part::FocusVisible => find(part.rows(info)),
                };
                found.unwrap_or((Shown::Unset, None))
            }
            Choice::If { condition, then, otherwise } => {
                let then = self.chosen(then, name, part, own);
                let otherwise = self.chosen(otherwise, name, part, own);
                let line = chosen_line(condition, then.1, otherwise.1);
                if self.same(&then.0, &otherwise.0) {
                    return (then.0, line);
                }
                // The condition, copied once for each property the two
                // sides do not agree on.
                self.meter.charge(1);
                (Shown::Chosen { condition: condition.clone(), then: Box::new(then.0), otherwise: Box::new(otherwise.0) }, line)
            }
        }
    }

    /// The value `shown`, a property of sides, gives its side `side` (0 the
    /// top, then clockwise), as CSS reads one to four: a part of sides
    /// written out or held apart, a choice of the side of each, or the one
    /// value of all four. `None` for sides that are not one to four.
    pub(super) fn side_of(&self, shown: &Shown, side: u8) -> Option<Shown> {
        Some(match shown {
            Shown::Apart(parts) => parts.get(primer_plan::property::words::side_of(parts.len(), side)?)?.clone(),
            Shown::Sides(sides) => match sides.get(primer_plan::property::words::side_of(sides.len(), side)?)? {
                Length::Points(points) => Shown::Fixed(Expr { span: Span::default(), ty: Ty::Number, kind: ExprKind::Number(*points) }),
                Length::Percent(percent) => Shown::Percent(*percent),
            },
            Shown::Chosen { condition, then, otherwise } => {
                let (then, otherwise) = (self.side_of(then, side)?, self.side_of(otherwise, side)?);
                if self.same(&then, &otherwise) {
                    then
                } else {
                    Shown::Chosen { condition: condition.clone(), then: Box::new(then), otherwise: Box::new(otherwise) }
                }
            }
            other => other.clone(),
        })
    }

    /// Whether `one` and `other` are one value, as `==` says, with every
    /// length tree compared here and none by `==`, whose walk no meter
    /// pays for ([`Tree`]): the one tree, as every element that takes a
    /// style holds, by where it is held, a unit however large; two read
    /// apart, as two styles that each write one `calc()` give, walked
    /// together a unit a node ([`Self::alike`]). The checker asks this
    /// wherever it compares two values. `==` is left only for what holds
    /// no tree: the last arm is reached for two values of one kind that
    /// holds none, or two of different kinds, which `==` tells apart by
    /// their kind alone; and a choice's condition is an expression.
    pub(super) fn same(&self, one: &Shown, other: &Shown) -> bool {
        self.meter.charge(1);
        match (one, other) {
            (Shown::Length(one), Shown::Length(other)) => one.is(other) || self.alike(one, other),
            (Shown::Apart(one), Shown::Apart(other)) => one.len() == other.len() && self.meter.each(one.iter().zip(other)).all(|(one, other)| self.same(one, other)),
            (
                Shown::Chosen { condition, then, otherwise },
                Shown::Chosen { condition: other_condition, then: other_then, otherwise: other_otherwise },
            ) => condition == other_condition && self.same(then, other_then) && self.same(otherwise, other_otherwise),
            _ => one == other,
        }
    }

    /// Whether two length trees hold the same arithmetic, walked together
    /// a unit a node: `false` once the work is spent, and the check is
    /// then refused as `limit.work`. The reader bounds how deep a tree
    /// goes, so the walk's stack is bounded.
    fn alike(&self, one: &Calc, other: &Calc) -> bool {
        if !self.meter.charge(1) {
            return false;
        }
        match (one, other) {
            (Calc::Points(one), Calc::Points(other)) => one == other,
            (Calc::Inset(one), Calc::Inset(other)) => one == other,
            (Calc::Width, Calc::Width) | (Calc::Height, Calc::Height) => true,
            (Calc::Rem(one), Calc::Rem(other)) => one == other,
            (Calc::StyleSize(one), Calc::StyleSize(other)) | (Calc::StyleWeight(one), Calc::StyleWeight(other)) => one == other,
            (Calc::Add(left, right), Calc::Add(other_left, other_right)) | (Calc::Subtract(left, right), Calc::Subtract(other_left, other_right)) => {
                self.alike(left, other_left) && self.alike(right, other_right)
            }
            (Calc::Multiply(length, by), Calc::Multiply(other_length, other_by)) | (Calc::Divide(length, by), Calc::Divide(other_length, other_by)) => {
                by == other_by && self.alike(length, other_length)
            }
            _ => false,
        }
    }
}

fn written_family_with(meter: &super::meter::Meter, shown: &Shown) -> Option<Option<String>> {
    meter.charge(1);
    match shown {
        Shown::Fixed(Expr { kind: ExprKind::Text(name), .. }) => Some(Some(name.clone())),
        Shown::Unset => Some(None),
        Shown::Chosen { then, otherwise, .. } => {
            let then = written_family_with(meter, then)?;
            (written_family_with(meter, otherwise)? == then).then_some(then)
        }
        _ => None,
    }
}

fn slants_with(meter: &super::meter::Meter, shown: &Shown) -> (bool, bool) {
    meter.charge(1);
    match shown {
        Shown::Keyword(word) | Shown::Fixed(Expr { kind: ExprKind::Text(word), .. }) => {
            (word.as_str() != primer_plan::property::words::ITALIC, word.as_str() == primer_plan::property::words::ITALIC)
        }
        Shown::Unset => (true, false),
        Shown::Chosen { then, otherwise, .. } => {
            let (then, otherwise) = (slants_with(meter, then), slants_with(meter, otherwise));
            (then.0 || otherwise.0, then.1 || otherwise.1)
        }
        _ => (true, true),
    }
}

fn weights_with(meter: &super::meter::Meter, shown: &Shown, weights: &mut Vec<f64>) -> bool {
    meter.charge(1);
    let weight = match shown {
        Shown::Fixed(Expr { kind: ExprKind::Number(weight), .. }) => *weight,
        Shown::Keyword(word) => match meter.each(primer_plan::property::words::WEIGHT_WORDS).find(|(known, _)| *known == word.as_str()) {
            Some((_, weight)) => *weight,
            None => return false,
        },
        Shown::Unset => primer_plan::property::words::NORMAL_WEIGHT,
        Shown::Length(tree) => match &**tree {
            Calc::StyleWeight(style) => style.default_weight(),
            _ => return false,
        },
        Shown::Chosen { then, otherwise, .. } => return weights_with(meter, then, weights) && weights_with(meter, otherwise, weights),
        _ => return false,
    };
    weights.push(weight);
    true
}

/// Computes the final [`FaceDecl`] of a text-showing element from its combined
/// `face_from` (`font-family`, `font-style`), `attributes` (`font-weight`),
/// `disabled`, and program `fonts`. Used by `emit/slots.rs` after applying all
/// instance overrides (including paragraph + run and wrapper chains).
pub(crate) fn select_face(
    meter: &super::meter::Meter,
    fonts: &[(String, Vec<FaceFile>)],
    disabled: Option<&Shown>,
    face_from: &[AttributeDecl],
    attributes: &[AttributeDecl],
) -> FaceDecl {
    let family = meter.each(face_from).find(|a| a.name.text == words::FONT_FAMILY);
    let style = meter.each(face_from).find(|a| a.name.text == words::FONT_STYLE);
    let weight = meter.each(attributes).find(|a| a.name.text == words::FONT_WEIGHT);
    let slants = match style.map(|s| s.held(disabled)) {
        None => (true, false),
        Some((value, part)) => {
            let (u, i) = slants_with(meter, value);
            let (pu, pi) = part.map_or((false, false), |(_, p)| slants_with(meter, p));
            (u || pu, i || pi)
        }
    };
    let weights = match weight.map(|w| w.held(disabled)) {
        None => Some(vec![primer_plan::property::words::NORMAL_WEIGHT]),
        Some((value, part)) => {
            let mut weights = Vec::new();
            let known = weights_with(meter, value, &mut weights)
                && part.is_none_or(|(_, p)| weights_with(meter, p, &mut weights));
            known.then_some(weights)
        }
    };
    let name = match family {
        None => None,
        Some(fam) => {
            let (value, part) = fam.held(disabled);
            let name = written_family_with(meter, value);
            let fixed = match (&name, part) {
                (Some(_), Some((_, part))) => written_family_with(meter, part) == name,
                (named, None) => named.is_some(),
                (None, Some(_)) => false,
            };
            match name.filter(|_| fixed) {
                Some(name) => name,
                None => return FaceDecl::UPRIGHT,
            }
        }
    };
    let Some(name) = name else {
        return match slants {
            (true, true) => {
                let face = |italic| FaceFile { weights: words::WEIGHTS, italic, path: None };
                FaceDecl::Running { files: vec![face(false), face(true)], slant: style.cloned() }
            }
            (_, italic) => FaceDecl::Platform { italic },
        };
    };
    let Some((_, faces)) = meter.each(fonts).find(|(n, _)| n == &name) else {
        return FaceDecl::UPRIGHT;
    };
    let reached = match faces.as_slice() {
        [] => return FaceDecl::UPRIGHT,
        [_] => vec![0],
        _ => {
            let mut out = Vec::new();
            for italic in [false, true].into_iter().filter(|&italic| if italic { slants.1 } else { slants.0 }) { // unmetered: two
                match weights.as_deref() {
                    Some(ws) => {
                        for &w in meter.each(ws) {
                            meter.charge(faces.len());
                            out.extend(nearest(faces, w, italic));
                        }
                    }
                    None => {
                        if let Some((start, drawn)) = drawn_slant(faces, italic) {
                            meter.charge(drawn.len());
                            out.extend(start..start.saturating_add(drawn.len()));
                        }
                    }
                }
            }
            // unmetered: the faces of one font, charged as each was reached
            out.sort_unstable();
            out.dedup();
            out
        }
    };
    let mut files = Vec::new();
    for at in meter.each(reached) {
        if let Some(face) = faces.get(at) {
            meter.charge(face.path.as_ref().map_or(1, String::len));
            files.push(face.clone());
        }
    }
    match files.len() {
        0 => FaceDecl::UPRIGHT,
        1 => files.pop().and_then(|one| one.path).map_or(FaceDecl::UPRIGHT, FaceDecl::File),
        _ => FaceDecl::Running { files, slant: style.cloned() },
    }
}

/// Captures pre-fold `border-*-width` attributes for any side whose
/// `border-*-style` is or may be `"none"`, so instance overrides that switch
/// `border-*-style` back to `"solid"` recover the authored widths.
pub(crate) fn raw_border_widths_before_fold(
    meter: &super::meter::Meter,
    disabled: Option<&Shown>,
    attributes: &[AttributeDecl],
) -> Vec<AttributeDecl> {
    let mut raw = Vec::new();
    for (width_name, style_name) in words::BORDER_WIDTH_SIDES.into_iter().zip(words::BORDER_STYLE_SIDES) { // unmetered: four sides
        let Some(style) = meter.each(attributes).find(|a| a.name.text == style_name) else { continue };
        let folds_value = style_may_be_none_with(meter, &style.value);
        let folds_disabled = disabled.is_some()
            && style.disabled.as_ref().map_or(folds_value, |part| style_may_be_none_with(meter, part));
        if !folds_value && !folds_disabled {
            continue;
        }
        if let Some(width) = meter.each(attributes).find(|a| a.name.text == width_name) {
            raw.push(width.clone());
        }
    }
    raw
}

/// Whether `shown` leaves the property unset on either side of a choice.
pub(super) fn holds_unset(meter: &super::meter::Meter, shown: &Shown) -> bool {
    meter.charge(1);
    match shown {
        Shown::Unset => true,
        Shown::Chosen { then, otherwise, .. } => holds_unset(meter, then) || holds_unset(meter, otherwise),
        _ => false,
    }
}

/// Replaces every [`Shown::Unset`] branch of `own` with `fallback`, leaving
/// authored branches untouched. Shared by `check/overrides.rs` and `emit/slots.rs`
/// for partial run-class inheritance.
pub(crate) fn fill_unset_shown(meter: &super::meter::Meter, own: &Shown, fallback: &Shown) -> Shown {
    meter.charge(1);
    match own {
        Shown::Unset => fallback.clone(),
        Shown::Chosen { condition, then, otherwise } => Shown::Chosen {
            condition: condition.clone(),
            then: Box::new(fill_unset_shown(meter, then, fallback)),
            otherwise: Box::new(fill_unset_shown(meter, otherwise, fallback)),
        },
        _ => own.clone(),
    }
}

/// Expands the six shorthands collapsed by [`resolve_borders_and_shorthands`]
/// (`border-width`, `border-color`, `border-style`, `border-radius`, `gap`,
/// `overflow`) back into their longhands so instance overrides merge cleanly
/// without leaving overlapping shorthand + longhand writers.
pub(crate) fn expand_collapsed_shorthands(meter: &super::meter::Meter, attributes: &mut Vec<AttributeDecl>) {
    let input = core::mem::take(attributes);
    let mut out = Vec::new();
    for attr in meter.each(input) {
        let sides: Option<&[&str]> = match attr.name.text.as_str() {
            "border-width" => Some(&words::BORDER_WIDTH_SIDES),
            "border-color" => Some(&words::BORDER_COLOR_SIDES),
            "border-style" => Some(&words::BORDER_STYLE_SIDES),
            words::BORDER_RADIUS => Some(&words::BORDER_RADIUS_CORNERS),
            "gap" => Some(&["row-gap", "column-gap"]),
            words::OVERFLOW => Some(&["overflow-x", "overflow-y"]),
            _ => None,
        };
        if let Some(sides) = sides {
            for &side in sides { // unmetered: at most four sides
                meter.charge(side.len() + out.len());
                out.retain(|existing: &AttributeDecl| existing.name.text != side); // unmetered: charged above
                out.push(AttributeDecl {
                    span: attr.span,
                    name: syn::Name { text: side.to_owned(), span: attr.name.span },
                    value: attr.value.clone(),
                    from: attr.from,
                    disabled: attr.disabled.clone(),
                    lines: attr.lines,
                });
            }
        } else {
            out.push(attr);
        }
    }
    *attributes = out;
}

/// Shared border-style `"none"` width folding and uniform shorthand collapsing
/// used by both [`Checker::borders_resolved`] and instance-override merging in
/// `emit/slots.rs`.
pub(crate) fn resolve_borders_and_shorthands(
    meter: &super::meter::Meter,
    disabled: Option<&Shown>,
    attributes: &mut Vec<AttributeDecl>,
) {
    for (width_name, style_name) in words::BORDER_WIDTH_SIDES.into_iter().zip(words::BORDER_STYLE_SIDES) { // unmetered: four sides
        let Some(style_pos) = meter.each(attributes.iter()).position(|attribute| attribute.name.text == style_name) else { continue };
        let Some(width_pos) = meter.each(attributes.iter()).position(|attribute| attribute.name.text == width_name) else { continue };
        let Some((style_value, style_disabled)) = attributes.get(style_pos).map(|style| (style.value.clone(), style.disabled.clone())) else { continue };
        let folds_value = style_may_be_none_with(meter, &style_value);
        let folds_disabled = disabled.is_some() && style_disabled.as_ref().map_or(folds_value, |part| style_may_be_none_with(meter, part));
        if !folds_value && !folds_disabled {
            continue;
        }
        let Some(width) = attributes.get_mut(width_pos) else { continue };
        let own_value = width.value.clone();
        let own_disabled = width.disabled.clone();
        let folded_value = if folds_value { width_under_style_with(meter, &own_value, &style_value) } else { own_value.clone() };
        let folded_disabled = if own_disabled.is_some() || (disabled.is_some() && style_disabled.is_some()) {
            let w_dis = own_disabled.as_ref().unwrap_or(&own_value);
            let s_dis = style_disabled.as_ref().unwrap_or(&style_value);
            let folded = width_under_style_with(meter, w_dis, s_dis);
            if own_disabled.is_none() && same_shown_with(meter, &folded, &folded_value) { None } else { Some(folded) }
        } else {
            None
        };
        if !same_shown_with(meter, &folded_value, &own_value) {
            width.value = folded_value;
        }
        width.disabled = folded_disabled;
    }
    let transitioned: Vec<String> = attributes
        .iter() // unmetered: scanned once over an element's attributes
        .find(|attribute| attribute.name.text == words::TRANSITION)
        .and_then(|attribute| match &attribute.value {
            Shown::Transition(eased) => Some(eased.iter().map(|one| one.property.clone()).collect()), // unmetered: bounded list of eased properties
            _ => None,
        })
        .unwrap_or_default();
    // unmetered: four border/corner property groups
    for (shorthand, [s0, s1, s2, s3]) in [
        ("border-width", words::BORDER_WIDTH_SIDES),
        ("border-color", words::BORDER_COLOR_SIDES),
        ("border-style", words::BORDER_STYLE_SIDES),
        (words::BORDER_RADIUS, words::BORDER_RADIUS_CORNERS),
    ] {
        let group = [s0, s1, s2, s3];
        if transitioned.iter().any(|name| group.contains(&name.as_str())) { // unmetered: bounded list of eased properties
            continue;
        }
        let find = |side: &str| meter.each(attributes.iter()).position(|attribute| attribute.name.text == side);
        let (Some(p0), Some(p1), Some(p2), Some(p3)) = (find(s0), find(s1), find(s2), find(s3)) else { continue };
        let (Some(a0), Some(a1), Some(a2), Some(a3)) = (attributes.get(p0), attributes.get(p1), attributes.get(p2), attributes.get(p3)) else { continue };
        let same_disabled = |one: Option<&Shown>, other: Option<&Shown>| match (one, other) {
            (None, None) => true,
            (Some(one), Some(other)) => same_shown_with(meter, one, other),
            _ => false,
        };
        let matches_first = |other: &AttributeDecl| {
            other.span == a0.span
                && other.from == a0.from
                && other.lines == a0.lines
                && same_shown_with(meter, &other.value, &a0.value)
                && same_disabled(other.disabled.as_ref(), a0.disabled.as_ref())
        };
        if !(matches_first(a1) && matches_first(a2) && matches_first(a3)) {
            continue;
        }
        let mut collapsed = a0.clone();
        meter.charge(shorthand.len());
        collapsed.name.text = shorthand.to_string();
        let mut order = [p0, p1, p2, p3];
        // unmetered: four sides
        order.sort_unstable();
        let [keep, r1, r2, r3] = order;
        if let Some(slot) = attributes.get_mut(keep) {
            *slot = collapsed;
        }
        attributes.remove(r3);
        attributes.remove(r2);
        attributes.remove(r1);
    }
    let collapse_pair = |attributes: &mut Vec<AttributeDecl>, shorthand: &str, a_name: &str, b_name: &str, allow: fn(&Shown) -> bool| {
        let Some(pa) = meter.each(attributes.iter()).position(|a| a.name.text == a_name) else { return };
        let Some(pb) = meter.each(attributes.iter()).position(|a| a.name.text == b_name) else { return };
        let (Some(aa), Some(ab)) = (attributes.get(pa), attributes.get(pb)) else { return };
        let same_disabled = match (aa.disabled.as_ref(), ab.disabled.as_ref()) {
            (None, None) => true,
            (Some(one), Some(other)) => same_shown_with(meter, one, other),
            _ => false,
        };
        if aa.span != ab.span
            || aa.from != ab.from
            || aa.lines != ab.lines
            || !same_shown_with(meter, &aa.value, &ab.value)
            || !same_disabled
            || !allow(&aa.value)
            || !aa.disabled.as_ref().is_none_or(allow)
        {
            return;
        }
        let mut collapsed = aa.clone();
        meter.charge(shorthand.len());
        collapsed.name.text = shorthand.to_string();
        let (keep, remove) = if pa < pb { (pa, pb) } else { (pb, pa) };
        if let Some(slot) = attributes.get_mut(keep) {
            *slot = collapsed;
        }
        attributes.remove(remove);
    };
    collapse_pair(attributes, "gap", "row-gap", "column-gap", |_| true);
    collapse_pair(attributes, words::OVERFLOW, "overflow-x", "overflow-y", is_plain_overflow);
}

fn style_may_be_none_with(meter: &super::meter::Meter, shown: &Shown) -> bool {
    meter.charge(1);
    match shown {
        Shown::Keyword(word) => word == words::NONE,
        Shown::Fixed(Expr { kind: ExprKind::Text(word), .. }) => word == words::NONE,
        Shown::Bound(expr) => expr.ty != Ty::Refused,
        Shown::Chosen { then, otherwise, .. } => style_may_be_none_with(meter, then) || style_may_be_none_with(meter, otherwise),
        _ => false,
    }
}

fn width_under_style_with(meter: &super::meter::Meter, width: &Shown, style: &Shown) -> Shown {
    meter.charge(1);
    let zero = || Shown::Fixed(Expr { span: Span::default(), ty: Ty::Number, kind: ExprKind::Number(0.0) });
    match style {
        Shown::Keyword(word) if word == words::NONE => zero(),
        Shown::Fixed(Expr { kind: ExprKind::Text(word), .. }) if word == words::NONE => zero(),
        Shown::Keyword(_) | Shown::Fixed(_) | Shown::Unset => width.clone(),
        Shown::Bound(expr) if expr.ty == Ty::Refused => width.clone(),
        Shown::Bound(expr) => {
            let is_none = Expr {
                span: expr.span,
                ty: Ty::Boolean,
                kind: ExprKind::Binary {
                    operator: syn::Operator::Equal,
                    left: Box::new(expr.clone()),
                    right: Box::new(Expr { span: expr.span, ty: Ty::Text, kind: ExprKind::Text(words::NONE.to_string()) }),
                },
            };
            when_shown_with(meter, &is_none, zero(), width.clone())
        }
        Shown::Chosen { condition, then, otherwise } => {
            let then = width_under_style_with(meter, &narrowed_shown_with(meter, width, condition, true), then);
            let otherwise = width_under_style_with(meter, &narrowed_shown_with(meter, width, condition, false), otherwise);
            when_shown_with(meter, condition, then, otherwise)
        }
        _ => width.clone(),
    }
}

fn narrowed_shown_with(meter: &super::meter::Meter, shown: &Shown, condition: &Expr, holds: bool) -> Shown {
    meter.charge(1);
    match shown {
        Shown::Chosen { condition: other, then, otherwise } if other == condition => {
            narrowed_shown_with(meter, if holds { then } else { otherwise }, condition, holds)
        }
        Shown::Chosen { condition: other, then, otherwise } => {
            when_shown_with(meter, other, narrowed_shown_with(meter, then, condition, holds), narrowed_shown_with(meter, otherwise, condition, holds))
        }
        other => other.clone(),
    }
}

fn when_shown_with(meter: &super::meter::Meter, condition: &Expr, then: Shown, otherwise: Shown) -> Shown {
    match condition.kind {
        _ if same_shown_with(meter, &then, &otherwise) => then,
        ExprKind::Boolean(true) => then,
        ExprKind::Boolean(false) => otherwise,
        _ => {
            meter.charge(1);
            Shown::Chosen { condition: condition.clone(), then: Box::new(then), otherwise: Box::new(otherwise) }
        }
    }
}

fn same_shown_with(meter: &super::meter::Meter, one: &Shown, other: &Shown) -> bool {
    meter.charge(1);
    match (one, other) {
        (Shown::Length(one), Shown::Length(other)) => one.is(other) || alike_calc_with(meter, one, other),
        (Shown::Apart(one), Shown::Apart(other)) => one.len() == other.len() && meter.each(one.iter().zip(other)).all(|(one, other)| same_shown_with(meter, one, other)),
        (
            Shown::Chosen { condition, then, otherwise },
            Shown::Chosen { condition: other_condition, then: other_then, otherwise: other_otherwise },
        ) => condition == other_condition && same_shown_with(meter, then, other_then) && same_shown_with(meter, otherwise, other_otherwise),
        _ => one == other,
    }
}

fn alike_calc_with(meter: &super::meter::Meter, one: &Calc, other: &Calc) -> bool {
    if !meter.charge(1) {
        return false;
    }
    match (one, other) {
        (Calc::Points(one), Calc::Points(other)) => one == other,
        (Calc::Inset(one), Calc::Inset(other)) => one == other,
        (Calc::Width, Calc::Width) | (Calc::Height, Calc::Height) => true,
        (Calc::Rem(one), Calc::Rem(other)) => one == other,
        (Calc::StyleSize(one), Calc::StyleSize(other)) | (Calc::StyleWeight(one), Calc::StyleWeight(other)) => one == other,
        (Calc::Add(left, right), Calc::Add(other_left, other_right)) | (Calc::Subtract(left, right), Calc::Subtract(other_left, other_right)) => {
            alike_calc_with(meter, left, other_left) && alike_calc_with(meter, right, other_right)
        }
        (Calc::Multiply(length, by), Calc::Multiply(other_length, other_by)) | (Calc::Divide(length, by), Calc::Divide(other_length, other_by)) => {
            by == other_by && alike_calc_with(meter, length, other_length)
        }
        _ => false,
    }
}

/// What to write for a `::` part that is not `::placeholder`, under an
/// element (`view.part`) or in a style (`style.part`): for a part no CSS
/// writer would reach for here, `kind`'s own remedy.
pub(super) fn part_remedy(kind: ids::Kind, name: &str) -> Remedy {
    match name {
        "before" | "after" => Remedy::here(
            Written::PartGenerated,
            "Write the element the `::before` or `::after` would have drawn, as its own `text` or box.",
        ),
        "selection" => Remedy::here(Written::PartSelection, "Take `::selection` out: a field's selection takes its text's `color`."),
        _ => kind.remedy(),
    }
}

/// The smallest and largest `-primer-press-scale` multipliers kept on
/// `LayoutCssStyle.pressScale`: values past either limit are held, never
/// refused (`nux-runtime` requires `pressScale > 0` and finite `f32`).
const PRESS_SCALE_MIN: f64 = 0.01;
const PRESS_SCALE_MAX: f64 = f32::MAX as f64;

/// A style's look, or one of its parts.
#[derive(Debug, Clone, Copy)]
enum Part {
    Look,
    Disabled,
    Checked,
    Active,
    Hover,
    FocusVisible,
}

impl Part {
    /// Its rows in `info`.
    fn rows<'s, 'a>(self, info: &'s super::StyleInfo<'a>) -> &'s [Row<'a>] {
        match self {
            Self::Look => &info.look,
            Self::Disabled => &info.disabled,
            Self::Checked => &info.checked,
            Self::Active => &info.active,
            Self::Hover => &info.hover,
            Self::FocusVisible => &info.focus_visible,
        }
    }
}

/// The line of a style a value chosen between two by `condition` (a
/// `class=` choice, or a part's state) shows, of `then`'s and
/// `otherwise`'s: the side's that shows where the condition is written
/// out, the one line where both sides show it, and else none. A value
/// that chooses as the view runs names no one line.
fn chosen_line(condition: &Expr, then: Option<StyleLine>, otherwise: Option<StyleLine>) -> Option<StyleLine> {
    match condition.kind {
        ExprKind::Boolean(true) => then,
        ExprKind::Boolean(false) => otherwise,
        _ => then.filter(|_| then == otherwise),
    }
}

/// Whether a part's state, `condition`, can hold: anything but `false`
/// written out.
fn can_hold(condition: &Expr) -> bool {
    !matches!(condition.kind, ExprKind::Boolean(false))
}

/// Whether a `Shown` overflow value only takes experience-compatible plain
/// keywords (`"visible"` or `"hidden"`), so uniform `overflow-x`/`overflow-y`
/// can safely collapse back to `overflow`.
fn is_plain_overflow(shown: &Shown) -> bool {
    match shown {
        Shown::Keyword(w) => matches!(w.as_str(), "visible" | "hidden"),
        Shown::Fixed(Expr { kind: ExprKind::Text(w), .. }) => matches!(w.as_str(), "visible" | "hidden"),
        Shown::Unset => true,
        Shown::Chosen { then, otherwise, .. } => is_plain_overflow(then) && is_plain_overflow(otherwise),
        _ => false,
    }
}

/// The styles a choice names, in order, the `then` side first.
fn leaves_of(choice: &Choice, out: &mut Vec<usize>) {
    let mut pending = vec![choice];
    // unmetered: the choices one `class=` writes, which the reader bounds
    while let Some(choice) = pending.pop() {
        match choice {
            Choice::Style(style) => out.push(*style),
            Choice::If { then, otherwise, .. } => {
                pending.push(otherwise);
                pending.push(then);
            }
        }
    }
}

/// The parts of quoted text, split at the spaces outside brackets, each
/// with the number of characters before it.
fn bracketed_parts(text: &str) -> Vec<(usize, &str)> {
    let mut parts = Vec::new();
    let (mut depth, mut start): (usize, Option<(usize, usize)>) = (0, None);
    // unmetered: the text is charged where it is read
    for (count, (index, c)) in text.char_indices().enumerate() {
        if c.is_whitespace() && depth == 0 {
            if let Some((count, from)) = start.take() {
                parts.push((count, text.get(from..index).unwrap_or_default()));
            }
            continue;
        }
        if start.is_none() {
            start = Some((count, index));
        }
        if words::OPEN.contains(c) {
            depth = depth.saturating_add(1);
        } else if words::CLOSE.contains(c) {
            depth = depth.saturating_sub(1);
        }
    }
    if let Some((count, from)) = start {
        parts.push((count, text.get(from..).unwrap_or_default()));
    }
    parts
}

/// Whether `text` holds a `/` outside brackets (`(` .. `)`), as CSS's
/// elliptical `border-radius` shorthand (`"16 / 8"`) does, while
/// `calc(32 / 2)` does not.
fn has_elliptical_slash(text: &str) -> bool {
    let mut depth = 0usize;
    // unmetered: the text is charged where it is read
    for c in text.chars() {
        if words::OPEN.contains(c) {
            depth = depth.saturating_add(1);
        } else if words::CLOSE.contains(c) {
            depth = depth.saturating_sub(1);
        } else if c == '/' && depth == 0 {
            return true;
        }
    }
    false
}

/// What a property that takes `takes` takes, for a message.
fn what(takes: Takes) -> String {
    let q = words::QUOTE;
    match takes {
        Takes::Length(Sign::AtLeastZero) => format!("a number of points, at least 0, such as `24`, or a percent in quotes, such as `{q}50%{q}`"),
        Takes::Length(Sign::Any) => format!("a number of points, such as `24` or `-8`, or a percent in quotes, such as `{q}50%{q}`"),
        Takes::Points(Sign::AtLeastZero) => "a number of points, at least 0, such as `24`".to_string(),
        Takes::Points(Sign::Any) => "a number of points, such as `24` or `-8`".to_string(),
        Takes::Sides(sign) => format!(
            "one to four lengths, each points or a percent{}, such as `24`, or in quotes, such as `{q}50%{q}` or `{q}64 24 34{q}`",
            if sign == Sign::Any { "" } else { " at least 0" }
        ),
        Takes::BorderWidths => format!("one to four widths in points, at least 0, such as `2`, or in quotes, such as `{q}1 2{q}`"),
        Takes::BorderColors => format!("one to four colors: `{}` and its hex digits, or tokens of the theme in quotes, such as `{q}ink edge{q}`", words::COLOR),
        Takes::BorderStyles => format!("one to four border styles ({}), in quotes", in_quotes(words::BORDER_STYLES)),
        Takes::Share => "a number of no unit, at least 0, such as `1`".to_string(),
        Takes::Fraction => format!("a number from 0 to 1, such as `0.4`, or a percent in quotes, such as `{q}40%{q}`"),
        Takes::Color => format!("a color: a token of the theme in quotes, or `{}` and its hex digits", words::COLOR),
        Takes::Keyword(known) => format!("{}, in quotes", in_quotes(known)),
        Takes::Weight(_) => "a number from 1 to 1000, such as `400` for normal or `700` for bold".to_string(),
        Takes::Family => format!("a font's name in quotes, as declared with `{}`", words::FONT),
        Takes::TextStyle => format!("one of the phone's text styles, in quotes: {}", in_quotes(words::TEXT_STYLES)),
        Takes::TextSize => format!("a number of points, at least 0, such as `24`, or one of the phone's text styles in quotes, such as `{q}body{q}`"),
        Takes::Translate => format!("one or two numbers of points, across and then down, quoted when there are two, such as `24` or `{q}0 24{q}`"),
        Takes::Scale => format!("one or two numbers or percents, across and then down, quoted when it is a percent or has two parts, such as `1.2`, `{q}120%{q}` or `{q}1 0.5{q}`"),
        Takes::Angle => format!("an angle: a number of degrees, such as `-30`, or quoted with its unit, such as `{q}-30deg{q}` or `{q}0.25turn{q}`"),
        Takes::Gradient => format!("one `{}(..)` or `{}(..)` in quotes, such as `{q}linear-gradient(90deg, #ff8a00, #e52e71){q}`", primer_plan::property::gradient::LINEAR, primer_plan::property::gradient::RADIAL),
        Takes::Transition => format!("each property a change eases, with a duration, a curve and a delay, in quotes, such as `{q}opacity 200ms ease-out{q}`"),
        Takes::Shadow => format!("one outer shadow in quotes, such as `{q}0 4 12 #00000040{q}`, or `{q}none{q}`"),
        Takes::Filter => format!("CSS filter functions in quotes, such as `{q}blur(8px) brightness(1.05){q}`, or `{q}none{q}`"),
        Takes::BackdropFilter => format!("CSS backdrop-filter functions in quotes, such as `{q}blur(20px) saturate(180%){q}`, or `{q}none{q}`"),
    }
}

/// `words`, each quoted, the last after `or`: `` `"left"`, `"center"` or
/// `"right"` ``.
fn in_quotes(known: &[&str]) -> String {
    let quoted: Vec<String> = known.iter().map(|word| format!("{}{word}{0}", words::QUOTE)).collect(); // unmetered: a fixed list of words
    let quoted: Vec<&str> = quoted.iter().map(String::as_str).collect(); // unmetered: as above
    words::either(&quoted)
}

/// A value of the kind `takes` says, for a message.
fn example(takes: Takes) -> String {
    let q = words::QUOTE;
    match takes {
        Takes::Length(_) | Takes::Points(_) | Takes::Sides(_) | Takes::BorderWidths | Takes::TextSize => "24".to_string(),
        Takes::Share => "1".to_string(),
        Takes::Fraction => "0.4".to_string(),
        Takes::Color | Takes::BorderColors => "#1d1d1f".to_string(),
        Takes::Keyword(known) => known.first().map_or_else(String::new, |word| format!("{q}{word}{q}")),
        Takes::BorderStyles => format!("{q}solid{q}"),
        Takes::Weight(_) => "600".to_string(),
        Takes::Family => format!("{q}Brand{q}"),
        Takes::TextStyle => format!("{q}title1{q}"),
        Takes::Translate => format!("{q}0 24{q}"),
        Takes::Scale => "1.2".to_string(),
        Takes::Angle => "-30".to_string(),
        Takes::Gradient => format!("{q}linear-gradient(90deg, #ff8a00, #e52e71){q}"),
        Takes::Transition => format!("{q}opacity 200ms ease-out{q}"),
        Takes::Shadow => format!("{q}0 4 12 #00000040{q}"),
        Takes::Filter => format!("{q}blur(8px) brightness(1.05){q}"),
        Takes::BackdropFilter => format!("{q}blur(20px) saturate(180%){q}"),
    }
}

/// The files a font names, for a message: `a TTF or OTF file`, by
/// [`words::FACE_SUFFIXES`].
fn face_files() -> String {
    // unmetered: a fixed list of words
    let kinds: Vec<String> = words::FACE_SUFFIXES.iter().map(|suffix| suffix.to_ascii_uppercase()).collect();
    // unmetered: as above
    format!("a {} file", kinds.join(" or "))
}

/// A number as an author writes it.
fn spelled(number: f64) -> String {
    if number.abs() >= 1e21 { format!("{number:e}") } else { format!("{number}") }
}

/// A value of the look written out, bare or as a part of quoted text: what
/// the one reading of such a value reads ([`Checker::literal`]).
#[derive(Debug, Clone, Copy)]
enum Literal<'s> {
    /// A number, with its sign: points, a share or a weight.
    Number(f64),
    /// A percent, with its sign.
    Percent(f64),
    /// `#` and its hex digits.
    Color(&'s str),
    /// A word: one a property takes, or a token of the theme.
    Word(&'s str),
}

/// A value written bare, as a value of the look: a number or a percent,
/// with a `-` before it or not, a color or a word. `None` for a value
/// worked out, or read as the view runs.
fn bare(value: &syn::Expr) -> Option<Literal<'_>> {
    match &value.kind {
        syn::ExprKind::Number(number) => Some(Literal::Number(*number)),
        syn::ExprKind::Percent(percent) => Some(Literal::Percent(*percent)),
        syn::ExprKind::Negative(inner) => match inner.kind {
            syn::ExprKind::Number(number) => Some(Literal::Number(-number)),
            syn::ExprKind::Percent(percent) => Some(Literal::Percent(-percent)),
            _ => None,
        },
        syn::ExprKind::Color(color) => Some(Literal::Color(color)),
        syn::ExprKind::Name(word) => Some(Literal::Word(word)),
        _ => None,
    }
}

/// A part of quoted text, as a value of the look: read as it is written
/// bare.
fn written(part: &str) -> Literal<'_> {
    match length(part) {
        Some(Length::Points(number)) => Literal::Number(number),
        Some(Length::Percent(percent)) => Literal::Percent(percent),
        None if hex(part) => Literal::Color(part),
        None => Literal::Word(part),
    }
}

/// `written`, the source at `at` on one line, with `edit`, of a place
/// inside it, made: what the source there is once the edit is in place.
/// `None` when the edit reaches outside it.
fn edited_source(written: &str, at: Span, edit: &Edit) -> Option<String> {
    let within = |pos: syn::Pos| (pos.line == at.start.line).then(|| pos.column.checked_sub(at.start.column)).flatten().and_then(|column| usize::try_from(column).ok());
    let (from, to) = (within(edit.at.start)?, within(edit.at.end)?);
    let count = written.chars().count(); // unmetered: the source at one value, charged where it was taken
    if from > to || to > count {
        return None;
    }
    let (before, after) = (written.chars().take(from), written.chars().skip(to)); // unmetered: as above
    Some(before.chain(edit.text.chars()).chain(after).collect()) // unmetered: as above
}

/// Where text a value of the look is read from comes from
/// ([`Checker::look_text`]), which each caller says: the reader never
/// guesses it from the text.
#[derive(Clone, Copy)]
pub(super) enum TextAt {
    /// Written in quotes at `quoted`, its quotes and all.
    Written { quoted: Span },
    /// Worked out when the file compiles, as a call of a `fn` folded, or
    /// not yet written, given for a value whose whole place is `whole`:
    /// nothing inside it is written, so nothing inside it is placed or
    /// edited.
    WorkedOut { whole: Span },
}

/// What an edit of a refusal of the look writes, as the reader reads it
/// once it is in place ([`Checker::look_edit`]).
#[derive(Clone, Copy)]
pub(super) enum Reading<'s> {
    /// Quoted text, the value of `property`, which takes `takes`.
    Quoted { property: &'s str, takes: Takes, text: &'s str },
    /// A number written bare, the value of `property`.
    Bare { property: &'s str, takes: Takes, number: f64 },
    /// Quoted text, a token's value of the `theme`.
    Token(&'s str),
    /// Quoted text, a frame's `animation-timing-function`.
    Curve(&'s str),
    /// Quoted text, the value of `name` on a drawing's part, or on its
    /// `svg` when `root` ([`Checker::part_reads`]).
    Part { name: &'s str, text: &'s str, root: bool },
}

/// A value written bare, `written`, as it is written in quotes, where the
/// parts of quoted text are split at its spaces: a percent or a length in
/// `rem` as the reader reads it, its number and its unit, so `- 10%`,
/// `-(10%)` and `- 1rem` are `-10%`, `-10%` and `-1rem`; anything else,
/// `calc(..)`, `env(..)`, `light-dark(..)` or a word, as it is written.
/// `value` is what was read there, when it was read as a value.
fn as_quoted(value: Option<&syn::Expr>, written: &str) -> String {
    let rems = |rems: f64| format!("{}{}", spelled(rems), words::REM);
    match value.map(|value| (bare(value), &value.kind)) {
        Some((Some(Literal::Percent(percent)), _)) => format!("{}{}", spelled(percent), primer_plan::property::words::PERCENT),
        Some((_, syn::ExprKind::Rem(count))) => rems(*count),
        Some((_, syn::ExprKind::Negative(inner))) => match inner.kind {
            syn::ExprKind::Rem(count) => rems(-count),
            _ => written.to_string(),
        },
        _ => written.to_string(),
    }
}

/// Whether `number`, written bare, is a value of a property that takes
/// `takes`: of its sign, and a number at all. One past what the scene
/// stores is held ([`held`]), never refused.
fn fits(takes: Takes, number: f64) -> bool {
    // A number at all: `held` has none for one that is not.
    !number.is_nan() && match takes {
        Takes::Length(sign) | Takes::Points(sign) | Takes::Sides(sign) => signed(sign, number),
        Takes::BorderWidths | Takes::TextSize => signed(Sign::AtLeastZero, number),
        Takes::Share => number >= 0.0,
        // Any number, held from 0 to 1 as CSS holds it.
        Takes::Fraction => true,
        Takes::Weight(_) => (words::WEIGHTS.0..=words::WEIGHTS.1).contains(&number),
        // Any number, held to what the scene stores ([`moved`]).
        Takes::Translate | Takes::Scale | Takes::Angle => true,
        Takes::Color
        | Takes::BorderColors
        | Takes::Keyword(_)
        | Takes::BorderStyles
        | Takes::Family
        | Takes::TextStyle
        | Takes::Gradient
        | Takes::Transition
        | Takes::Shadow
        | Takes::Filter
        | Takes::BackdropFilter => false,
    }
}

/// A `translate`, a `scale` or a `rotate` of `numbers` as written, in the
/// form the scene stores, each held ([`held`]), as every number written
/// out is. A `translate` is its two lengths
/// across and down, and one alone moves across only; a `scale` its two
/// sizes, and one alone is both, as CSS reads them; each is text of two
/// numbers, which the element's two records read a part each. A `rotate`
/// is its turn in radians. `None` for any other property.
fn moved(takes: Takes, numbers: &[f64], at: Span) -> Option<Shown> {
    Some(match stored_move(takes, numbers)? {
        StoredMove::Pair(text) => Shown::Fixed(Expr { span: at, ty: Ty::Text, kind: ExprKind::Text(text) }),
        StoredMove::Turn(radians) => Shown::Fixed(Expr { span: at, ty: Ty::Number, kind: ExprKind::Number(radians) }),
    })
}

/// A move as the scene stores it: a `translate` or a `scale` as text of
/// its two numbers, which the element's two records read a part each, and
/// a `rotate` as its turn in radians.
pub(crate) enum StoredMove {
    Pair(String),
    Turn(f64),
}

/// The one rule for a move's value as the scene stores it ([`moved`]), for
/// a value written out and for a frame's value worked out when the file
/// compiles alike: `numbers` as written, in points, sizes or degrees, each
/// held to a 32-bit float. `None` for any other property.
pub(crate) fn stored_move(takes: Takes, numbers: &[f64]) -> Option<StoredMove> {
    let pair = |across: f64, down: f64| Some(StoredMove::Pair(format!("{} {}", held(across)?, held(down)?)));
    match (takes, numbers) {
        (Takes::Translate, [across]) => pair(*across, 0.0),
        (Takes::Scale, [both]) => pair(*both, *both),
        (Takes::Translate | Takes::Scale, [across, down]) => pair(*across, *down),
        (Takes::Angle, [degrees]) => Some(StoredMove::Turn(held(degrees * RADIANS_PER_DEGREE)?)),
        _ => None,
    }
}

/// The radians in one degree, as CSS reads `1deg`: the scene stores a turn
/// in radians, and a turn is written in degrees.
const RADIANS_PER_DEGREE: f64 = std::f64::consts::PI / 180.0;

/// A turn worked out as the view runs, a number of degrees, as the scene
/// stores it: `expr` times [`RADIANS_PER_DEGREE`], worked out by the
/// machine where it is drawn. The one rule for a worked turn, as
/// [`stored_move`] is for a written one.
pub(crate) fn in_radians(expr: Expr) -> Expr {
    let span = expr.span;
    let right = Expr { span, ty: Ty::Number, kind: ExprKind::Number(RADIANS_PER_DEGREE) };
    Expr { span, ty: Ty::Number, kind: ExprKind::Binary { operator: syn::Operator::Multiply, left: Box::new(expr), right: Box::new(right) } }
}

/// A number written out as the scene stores it, an `f32`
/// ([`rive_compiler_svg::held_f32`]): one past what it holds is the
/// largest of its sign, never refused. `None` only for `NaN`, which no
/// number written out is.
pub(crate) fn held(number: f64) -> Option<f64> {
    rive_compiler_svg::held_f32(number).map(f64::from)
}

/// A number written out for a length, a size, a share or a fraction: as
/// written while an `f32` holds it, since the emitter narrows it, and
/// [`held`] past that.
fn kept(number: f64) -> Option<f64> {
    if (number as f32).is_finite() { Some(number) } else { held(number) }
}

/// Whether `number` is one a length of the sign `sign` takes.
fn signed(sign: Sign, number: f64) -> bool {
    sign == Sign::Any || number >= 0.0
}

/// The number of a part of quoted text written with a unit of CSS that
/// means a point: `24` of `24px`.
fn in_points(part: &str) -> Option<&str> {
    words::POINT_UNITS.iter().find_map(|suffix| part.strip_suffix(*suffix)).filter(|number| plain_number(number).is_some()) // unmetered: a fixed list
}

/// Whether a part of quoted text is a number written with a unit of CSS
/// that is a share of a font's size: `2em`.
fn in_font_units(part: &str) -> bool {
    words::FONT_UNITS.iter().any(|suffix| part.strip_suffix(*suffix).and_then(plain_number).is_some()) // unmetered: a fixed list
}

/// Whether a part of quoted text is a length in `rem`, as written bare:
/// digits, with at most one point among them and a `-` before them, and
/// `rem` straight after them.
fn rem_part(part: &str) -> bool {
    part.strip_suffix(words::REM).and_then(plain_number).is_some()
}

/// A part of quoted text read as a number or a percent, as written bare.
fn length(part: &str) -> Option<Length> {
    match part.strip_suffix(primer_plan::property::words::PERCENT) {
        Some(number) => plain_number(number).map(Length::Percent),
        None => plain_number(part).map(Length::Points),
    }
}

/// Digits, with at most one point among them and a `-` before them, as a
/// number is written bare: never a word such as `inf`.
fn plain_number(text: &str) -> Option<f64> {
    let digits = text.strip_prefix(words::MINUS).unwrap_or(text);
    let points = digits.chars().filter(|c| *c == words::DECIMAL_POINT).count(); // unmetered: a part of quoted text, charged where it is read
    // unmetered: as above
    let shaped = !digits.is_empty() && points <= 1 && digits.chars().all(|c| c.is_ascii_digit() || c == words::DECIMAL_POINT) && digits.chars().any(|c| c.is_ascii_digit());
    shaped.then(|| text.parse().ok()).flatten().filter(|number: &f64| number.is_finite())
}

/// Whether `#` and what follows is a color as the reader reads one: 3, 4,
/// 6 or 8 hex digits.
fn hex(part: &str) -> bool {
    let digits = part.strip_prefix(words::COLOR).unwrap_or_default();
    matches!(digits.len(), 3 | 4 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit()) // unmetered: at most 8 digits
}

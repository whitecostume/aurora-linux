//! Compile-time Fluent (`.ftl`) catalogue validator and typed Rust code generator.
//!
//! See `docs/adr/0005-localization.md` (L1):
//! - Catalogues live in `i18n/<lang>/<component>.ftl` at the workspace root.
//! - `zh-CN` is the source of truth for message IDs, attributes, and variables.
//! - Every language must match `zh-CN` completely and provide all CLDR cardinal
//!   plural categories it uses whenever a message selects on a count.
//! - Each crate calls [`generate`] from its `build.rs` to embed only its own
//!   component (and `common.ftl`) and generate typed `Key` enums and functions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use fluent_syntax::ast::{
    Entry, Expression, InlineExpression, Pattern, PatternElement, Resource, VariantKey,
};
use fluent_syntax::parser;

/// All nine 1.0 interface languages in BCP-47 directory spelling.
pub const LANGUAGES: [&str; 9] = ["zh-CN", "en", "ja", "it", "de", "fr", "es", "ru", "pt-BR"];

/// The canonical language whose message IDs and variables define the schema.
pub const SOURCE_LANG: &str = "zh-CN";

const PLURAL_KEYWORDS: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// Rust `aurora_i18n::Language` variant name for each BCP-47 directory.
fn language_variant(lang: &str) -> &'static str {
    match lang {
        "zh-CN" => "ZhCn",
        "en" => "En",
        "ja" => "Ja",
        "it" => "It",
        "de" => "De",
        "fr" => "Fr",
        "es" => "Es",
        "ru" => "Ru",
        "pt-BR" => "PtBr",
        other => panic!("unsupported language tag: {other}"),
    }
}

/// CLDR cardinal plural categories required by each 1.0 language in Fluent selectors.
///
/// Matches the runtime plural rules used by `fluent-bundle` (`intl-pluralrules`).
pub fn required_plural_categories(lang: &str) -> &'static [&'static str] {
    match lang {
        "zh-CN" | "ja" => &["other"],
        "en" | "de" | "it" | "fr" | "es" | "pt-BR" => &["one", "other"],
        "ru" => &["one", "few", "many", "other"],
        other => panic!("unsupported language tag: {other}"),
    }
}

#[derive(Debug, Clone, Default)]
struct PatternMeta {
    vars: BTreeSet<String>,
    /// Ordered variables as first encountered (used for stable function signatures).
    var_order: Vec<String>,
    /// `(variable_name, variant_keys)` for every plural `SelectExpression`.
    plural_selectors: Vec<(String, BTreeSet<String>)>,
    terms: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct MessageMeta {
    value: Option<PatternMeta>,
    attributes: BTreeMap<String, PatternMeta>,
}

#[derive(Debug, Clone, Default)]
struct ParsedFile {
    messages: BTreeMap<String, MessageMeta>,
    message_order: Vec<String>,
    terms: BTreeSet<String>,
    term_refs: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct ValidationSummary {
    pub languages: usize,
    pub components: Vec<String>,
    pub total_messages: usize,
}

fn parse_ftl(source: &str, label: &str) -> std::result::Result<ParsedFile, Vec<String>> {
    let resource: Resource<&str> = match parser::parse(source) {
        Ok(res) => res,
        Err((_, errs)) => {
            return Err(errs
                .into_iter()
                .map(|err| format!("{label}: Fluent syntax error: {err}"))
                .collect());
        }
    };

    let mut parsed = ParsedFile::default();
    let mut errors = Vec::new();

    for entry in &resource.body {
        match entry {
            Entry::Message(msg) => {
                let id = msg.id.name.to_string();
                if parsed.messages.contains_key(&id) {
                    errors.push(format!("{label}: duplicate message `{id}`"));
                    continue;
                }
                let value = msg.value.as_ref().map(analyze_pattern);
                let mut attributes = BTreeMap::new();
                for attr in &msg.attributes {
                    let attr_name = attr.id.name.to_string();
                    if attributes.contains_key(&attr_name) {
                        errors.push(format!("{label}: duplicate attribute `{id}.{attr_name}`"));
                        continue;
                    }
                    attributes.insert(attr_name, analyze_pattern(&attr.value));
                }
                parsed.message_order.push(id.clone());
                parsed
                    .messages
                    .insert(id, MessageMeta { value, attributes });
            }
            Entry::Term(term) => {
                let id = term.id.name.to_string();
                if !parsed.terms.insert(id.clone()) {
                    errors.push(format!("{label}: duplicate term `-{id}`"));
                }
                let meta = analyze_pattern(&term.value);
                parsed.term_refs.extend(meta.terms);
                for attr in &term.attributes {
                    let meta = analyze_pattern(&attr.value);
                    parsed.term_refs.extend(meta.terms);
                }
            }
            Entry::Comment(_)
            | Entry::GroupComment(_)
            | Entry::ResourceComment(_)
            | Entry::Junk { .. } => {}
        }
    }

    if errors.is_empty() {
        Ok(parsed)
    } else {
        Err(errors)
    }
}

fn analyze_pattern(pattern: &Pattern<&str>) -> PatternMeta {
    let mut meta = PatternMeta::default();
    visit_pattern(pattern, &mut meta);
    meta
}

fn visit_pattern(pattern: &Pattern<&str>, meta: &mut PatternMeta) {
    for element in &pattern.elements {
        if let PatternElement::Placeable { expression } = element {
            visit_expression(expression, meta);
        }
    }
}

fn visit_expression(expr: &Expression<&str>, meta: &mut PatternMeta) {
    match expr {
        Expression::Select { selector, variants } => {
            visit_inline(selector, meta);
            let mut keys = BTreeSet::new();
            let mut uses_plural_keyword = false;
            for variant in variants {
                match &variant.key {
                    VariantKey::Identifier { name } => {
                        if PLURAL_KEYWORDS.contains(name) {
                            uses_plural_keyword = true;
                        }
                        keys.insert((*name).to_string());
                    }
                    VariantKey::NumberLiteral { value } => {
                        keys.insert((*value).to_string());
                    }
                }
                visit_pattern(&variant.value, meta);
            }
            if uses_plural_keyword && let InlineExpression::VariableReference { id } = selector {
                meta.plural_selectors.push((id.name.to_string(), keys));
            }
        }
        Expression::Inline(inline) => visit_inline(inline, meta),
    }
}

fn visit_inline(inline: &InlineExpression<&str>, meta: &mut PatternMeta) {
    match inline {
        InlineExpression::VariableReference { id } => {
            let name = id.name.to_string();
            if meta.vars.insert(name.clone()) {
                meta.var_order.push(name);
            }
        }
        InlineExpression::TermReference { id, arguments, .. } => {
            meta.terms.insert(id.name.to_string());
            if let Some(args) = arguments {
                for pos in &args.positional {
                    visit_inline(pos, meta);
                }
                for named in &args.named {
                    visit_inline(&named.value, meta);
                }
            }
        }
        InlineExpression::FunctionReference { arguments, .. } => {
            for pos in &arguments.positional {
                visit_inline(pos, meta);
            }
            for named in &arguments.named {
                visit_inline(&named.value, meta);
            }
        }
        InlineExpression::Placeable { expression } => visit_expression(expression, meta),
        InlineExpression::StringLiteral { .. }
        | InlineExpression::NumberLiteral { .. }
        | InlineExpression::MessageReference { .. } => {}
    }
}

/// Validate the entire `i18n/` directory across all nine languages.
pub fn validate_catalogue_dir(
    i18n_root: &Path,
) -> std::result::Result<ValidationSummary, Vec<String>> {
    let mut errors = Vec::new();
    if !i18n_root.is_dir() {
        return Err(vec![format!(
            "i18n directory does not exist: {}",
            i18n_root.display()
        )]);
    }

    let expected_langs: BTreeSet<&str> = LANGUAGES.iter().copied().collect();
    match fs::read_dir(i18n_root) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir()
                    && let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && !expected_langs.contains(name)
                {
                    errors.push(format!(
                        "unexpected language directory `{name}` in {}",
                        i18n_root.display()
                    ));
                }
            }
        }
        Err(err) => {
            return Err(vec![format!(
                "failed to read {}: {err}",
                i18n_root.display()
            )]);
        }
    }

    for lang in LANGUAGES {
        let dir = i18n_root.join(lang);
        if !dir.is_dir() {
            errors.push(format!("missing language directory `{lang}`"));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let source_files = list_ftl_components(&i18n_root.join(SOURCE_LANG)).map_err(|e| vec![e])?;
    if source_files.is_empty() {
        return Err(vec![format!(
            "no .ftl files found in {}/{SOURCE_LANG}",
            i18n_root.display()
        )]);
    }

    for lang in LANGUAGES {
        if lang == SOURCE_LANG {
            continue;
        }
        let files = list_ftl_components(&i18n_root.join(lang)).map_err(|e| vec![e])?;
        for missing in source_files.difference(&files) {
            errors.push(format!("missing catalogue `i18n/{lang}/{missing}.ftl`"));
        }
        for extra in files.difference(&source_files) {
            errors.push(format!(
                "extra catalogue `i18n/{lang}/{extra}.ftl` not present in `{SOURCE_LANG}`"
            ));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // Parse common.ftl first (if present) so term references in other components resolve.
    let mut common_terms: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut total_messages = 0usize;
    let mut components: Vec<String> = source_files.iter().cloned().collect();
    if let Some(pos) = components.iter().position(|c| c == "common") {
        components.remove(pos);
        components.insert(0, "common".to_string());
    }

    for component in &components {
        match validate_component(i18n_root, component, &common_terms) {
            Ok((count, terms_by_lang)) => {
                total_messages += count;
                if component == "common" {
                    common_terms = terms_by_lang;
                }
            }
            Err(mut errs) => errors.append(&mut errs),
        }
    }

    if errors.is_empty() {
        Ok(ValidationSummary {
            languages: LANGUAGES.len(),
            components,
            total_messages,
        })
    } else {
        Err(errors)
    }
}

fn list_ftl_components(dir: &Path) -> std::result::Result<BTreeSet<String>, String> {
    let mut components = BTreeSet::new();
    let entries = fs::read_dir(dir).map_err(|e| format!("reading {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("reading entry in {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("ftl")
            && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        {
            components.insert(stem.to_string());
        }
    }
    Ok(components)
}

type TermsByLang = BTreeMap<&'static str, BTreeSet<String>>;

fn validate_component(
    i18n_root: &Path,
    component: &str,
    common_terms: &BTreeMap<&str, BTreeSet<String>>,
) -> std::result::Result<(usize, TermsByLang), Vec<String>> {
    let mut parsed_by_lang: BTreeMap<&'static str, ParsedFile> = BTreeMap::new();
    let mut errors = Vec::new();

    for lang in LANGUAGES {
        let path = i18n_root.join(lang).join(format!("{component}.ftl"));
        let label = format!("i18n/{lang}/{component}.ftl");
        let content = match fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                errors.push(format!("{label}: failed to read: {err}"));
                continue;
            }
        };
        match parse_ftl(&content, &label) {
            Ok(parsed) => {
                parsed_by_lang.insert(lang, parsed);
            }
            Err(mut errs) => errors.append(&mut errs),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    let source = &parsed_by_lang[SOURCE_LANG];

    // Collect every (message_id, attr_opt, var_name) that uses a plural selector in any language.
    let mut plural_vars: BTreeMap<(String, Option<String>), BTreeSet<String>> = BTreeMap::new();
    for parsed in parsed_by_lang.values() {
        for (id, msg) in &parsed.messages {
            if let Some(val) = &msg.value {
                for (var, _) in &val.plural_selectors {
                    plural_vars
                        .entry((id.clone(), None))
                        .or_default()
                        .insert(var.clone());
                }
            }
            for (attr, meta) in &msg.attributes {
                for (var, _) in &meta.plural_selectors {
                    plural_vars
                        .entry((id.clone(), Some(attr.clone())))
                        .or_default()
                        .insert(var.clone());
                }
            }
        }
    }

    // Check every language against zh-CN schema, plural completeness, and term resolution.
    for lang in LANGUAGES {
        let parsed = &parsed_by_lang[lang];
        let label = format!("i18n/{lang}/{component}.ftl");
        let required_plurals = required_plural_categories(lang);

        let mut known_terms = parsed.terms.clone();
        if let Some(shared) = common_terms.get(lang) {
            known_terms.extend(shared.iter().cloned());
        }

        // Verify terms referenced by other terms.
        for term_ref in &parsed.term_refs {
            if !known_terms.contains(term_ref) {
                errors.push(format!("{label}: undefined term `-{term_ref}`"));
            }
        }

        if lang != SOURCE_LANG {
            for id in source.messages.keys() {
                if !parsed.messages.contains_key(id) {
                    errors.push(format!("{label}: missing message `{id}`"));
                }
            }
            for id in parsed.messages.keys() {
                if !source.messages.contains_key(id) {
                    errors.push(format!(
                        "{label}: extra message `{id}` not present in `{SOURCE_LANG}`"
                    ));
                }
            }
        }

        for (id, src_msg) in &source.messages {
            let Some(msg) = parsed.messages.get(id) else {
                continue;
            };

            check_pattern_parity(
                &label,
                id,
                None,
                src_msg.value.as_ref(),
                msg.value.as_ref(),
                required_plurals,
                plural_vars.get(&(id.clone(), None)),
                &known_terms,
                &mut errors,
            );

            for attr in src_msg.attributes.keys() {
                if !msg.attributes.contains_key(attr) {
                    errors.push(format!("{label}: missing attribute `{id}.{attr}`"));
                }
            }
            for attr in msg.attributes.keys() {
                if !src_msg.attributes.contains_key(attr) {
                    errors.push(format!(
                        "{label}: extra attribute `{id}.{attr}` not present in `{SOURCE_LANG}`"
                    ));
                }
            }
            for (attr, src_attr) in &src_msg.attributes {
                if let Some(cur_attr) = msg.attributes.get(attr) {
                    check_pattern_parity(
                        &label,
                        id,
                        Some(attr),
                        Some(src_attr),
                        Some(cur_attr),
                        required_plurals,
                        plural_vars.get(&(id.clone(), Some(attr.clone()))),
                        &known_terms,
                        &mut errors,
                    );
                }
            }
        }
    }

    if errors.is_empty() {
        let msg_count = source.messages.len();
        let terms_by_lang = parsed_by_lang
            .into_iter()
            .map(|(lang, parsed)| (lang, parsed.terms))
            .collect();
        Ok((msg_count, terms_by_lang))
    } else {
        Err(errors)
    }
}

#[allow(clippy::too_many_arguments)]
fn check_pattern_parity(
    label: &str,
    msg_id: &str,
    attr: Option<&str>,
    src: Option<&PatternMeta>,
    cur: Option<&PatternMeta>,
    required_plurals: &[&str],
    expected_plural_vars: Option<&BTreeSet<String>>,
    known_terms: &BTreeSet<String>,
    errors: &mut Vec<String>,
) {
    let full_id = match attr {
        Some(a) => format!("{msg_id}.{a}"),
        None => msg_id.to_string(),
    };
    match (src, cur) {
        (Some(_), None) => {
            errors.push(format!("{label}: `{full_id}` is missing its value pattern"));
        }
        (None, Some(_)) => {
            errors.push(format!(
                "{label}: `{full_id}` has a value pattern not present in `{SOURCE_LANG}`"
            ));
        }
        (None, None) => {}
        (Some(s), Some(c)) => {
            for missing_var in s.vars.difference(&c.vars) {
                errors.push(format!(
                    "{label}: `{full_id}` is missing variable `${missing_var}`"
                ));
            }
            for extra_var in c.vars.difference(&s.vars) {
                errors.push(format!(
                    "{label}: `{full_id}` has unexpected variable `${extra_var}` not in `{SOURCE_LANG}`"
                ));
            }
            for term in &c.terms {
                if !known_terms.contains(term) {
                    errors.push(format!(
                        "{label}: `{full_id}` references undefined term `-{term}`"
                    ));
                }
            }
            // Any plural selector written in this language must cover all required CLDR categories.
            for (var, keys) in &c.plural_selectors {
                for &cat in required_plurals {
                    if !keys.contains(cat) {
                        errors.push(format!(
                            "{label}: `{full_id}` plural selector on `${var}` is missing CLDR category `[{cat}]`"
                        ));
                    }
                }
            }
            // If another language pluralizes on `$var`, any language with >1 cardinal category
            // must also provide a plural selector covering its categories.
            if required_plurals.len() > 1
                && let Some(vars) = expected_plural_vars
            {
                for var in vars {
                    if !c.plural_selectors.iter().any(|(v, _)| v == var) {
                        errors.push(format!(
                            "{label}: `{full_id}` must select plural variants on `${var}` covering {required_plurals:?}"
                        ));
                    }
                }
            }
        }
    }
}

/// Generate typed Rust bindings for `component` into `$OUT_DIR/i18n_<component>.rs`.
///
/// Call this from a crate's `build.rs`, then include the generated file with:
/// `include!(concat!(env!("OUT_DIR"), "/i18n_<component>.rs"));`
pub fn generate(component: &str, i18n_root: impl AsRef<Path>) -> Result<PathBuf> {
    let i18n_root = fs::canonicalize(i18n_root.as_ref())
        .with_context(|| format!("resolving i18n directory {}", i18n_root.as_ref().display()))?;

    for lang in LANGUAGES {
        let path = i18n_root.join(lang).join(format!("{component}.ftl"));
        println!("cargo:rerun-if-changed={}", path.display());
    }

    // Load common terms if generating a non-common component.
    let mut common_terms: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let mut has_common_files = false;
    if component != "common" && i18n_root.join(SOURCE_LANG).join("common.ftl").exists() {
        has_common_files = true;
        for lang in LANGUAGES {
            let path = i18n_root.join(lang).join("common.ftl");
            let content =
                fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
            let parsed = parse_ftl(&content, &format!("i18n/{lang}/common.ftl"))
                .map_err(|errs| anyhow::anyhow!("{}", errs.join("\n")))?;
            common_terms.insert(lang, parsed.terms);
        }
    }

    if let Err(errs) = validate_component(&i18n_root, component, &common_terms) {
        bail!(
            "i18n catalogue validation failed for `{component}`:\n  {}",
            errs.join("\n  ")
        );
    }

    // Parse all 9 files so we know which variables are numeric plural counts in any language
    // and whether this component references any term from `common.ftl`.
    let mut plural_vars: BTreeMap<(String, Option<String>), BTreeSet<String>> = BTreeMap::new();
    let mut uses_common_term = false;
    let mut source_parsed = None;
    for lang in LANGUAGES {
        let path = i18n_root.join(lang).join(format!("{component}.ftl"));
        let content = fs::read_to_string(&path)?;
        let parsed = parse_ftl(&content, &format!("i18n/{lang}/{component}.ftl"))
            .map_err(|errs| anyhow::anyhow!("{}", errs.join("\n")))?;
        let shared_terms = common_terms.get(lang);
        if let Some(shared) = shared_terms
            && parsed
                .term_refs
                .iter()
                .any(|t| shared.contains(t) && !parsed.terms.contains(t))
        {
            uses_common_term = true;
        }
        for (id, msg) in &parsed.messages {
            if let Some(val) = &msg.value {
                if let Some(shared) = shared_terms
                    && val
                        .terms
                        .iter()
                        .any(|t| shared.contains(t) && !parsed.terms.contains(t))
                {
                    uses_common_term = true;
                }
                for (var, _) in &val.plural_selectors {
                    plural_vars
                        .entry((id.clone(), None))
                        .or_default()
                        .insert(var.clone());
                }
            }
            for (attr, meta) in &msg.attributes {
                if let Some(shared) = shared_terms
                    && meta
                        .terms
                        .iter()
                        .any(|t| shared.contains(t) && !parsed.terms.contains(t))
                {
                    uses_common_term = true;
                }
                for (var, _) in &meta.plural_selectors {
                    plural_vars
                        .entry((id.clone(), Some(attr.clone())))
                        .or_default()
                        .insert(var.clone());
                }
            }
        }
        if lang == SOURCE_LANG {
            source_parsed = Some(parsed);
        }
    }
    let has_common = has_common_files && uses_common_term;
    if has_common {
        for lang in LANGUAGES {
            let common = i18n_root.join(lang).join("common.ftl");
            println!("cargo:rerun-if-changed={}", common.display());
        }
    }
    let source = source_parsed.expect("SOURCE_LANG parsed");

    let code = render_rust_module(component, &i18n_root, has_common, &source, &plural_vars);
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").context("OUT_DIR not set")?);
    let out_path = out_dir.join(format!("i18n_{component}.rs"));
    fs::write(&out_path, code).with_context(|| format!("writing {}", out_path.display()))?;
    Ok(out_path)
}

fn render_rust_module(
    component: &str,
    i18n_root: &Path,
    has_common: bool,
    source: &ParsedFile,
    plural_vars: &BTreeMap<(String, Option<String>), BTreeSet<String>>,
) -> String {
    let mut out = String::new();
    writeln!(
        out,
        "// @generated by aurora-i18n-build from i18n/zh-CN/{component}.ftl — do not edit.\n"
    )
    .unwrap();

    // Emit SOURCES array using include_str! with canonical forward-slash paths.
    writeln!(
        out,
        "#[allow(dead_code)]\npub const SOURCES: [(aurora_i18n::Language, &str); 9] = ["
    )
    .unwrap();
    for lang in LANGUAGES {
        let path = i18n_root.join(lang).join(format!("{component}.ftl"));
        let path_str = path.to_string_lossy().replace('\\', "/");
        writeln!(
            out,
            "    (aurora_i18n::Language::{}, include_str!({path_str:?})),",
            language_variant(lang)
        )
        .unwrap();
    }
    writeln!(out, "];\n").unwrap();

    if has_common {
        writeln!(
            out,
            "#[allow(dead_code)]\nconst COMMON_SOURCES: [(aurora_i18n::Language, &str); 9] = ["
        )
        .unwrap();
        for lang in LANGUAGES {
            let path = i18n_root.join(lang).join("common.ftl");
            let path_str = path.to_string_lossy().replace('\\', "/");
            writeln!(
                out,
                "    (aurora_i18n::Language::{}, include_str!({path_str:?})),",
                language_variant(lang)
            )
            .unwrap();
        }
        writeln!(out, "];\n").unwrap();
    }

    // Singleton ComponentBundle.
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn bundle() -> &'static aurora_i18n::ComponentBundle {{"
    )
    .unwrap();
    writeln!(
        out,
        "    static BUNDLE: std::sync::OnceLock<aurora_i18n::ComponentBundle> = std::sync::OnceLock::new();"
    )
    .unwrap();
    if has_common {
        writeln!(
            out,
            "    BUNDLE.get_or_init(|| aurora_i18n::ComponentBundle::new({component:?}, SOURCES, Some(COMMON_SOURCES)))"
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    BUNDLE.get_or_init(|| aurora_i18n::ComponentBundle::new({component:?}, SOURCES, None))"
        )
        .unwrap();
    }
    writeln!(out, "}}\n").unwrap();

    // Key enum for all messages in this component.
    writeln!(
        out,
        "#[allow(dead_code, clippy::enum_variant_names)]\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]"
    )
    .unwrap();
    writeln!(out, "pub enum Key {{").unwrap();
    for id in &source.message_order {
        writeln!(out, "    {},", to_pascal_case(id)).unwrap();
    }
    writeln!(out, "}}\n").unwrap();

    writeln!(out, "#[allow(dead_code)]\nimpl Key {{").unwrap();
    writeln!(out, "    pub const ALL: &'static [Self] = &[").unwrap();
    for id in &source.message_order {
        writeln!(out, "        Self::{},", to_pascal_case(id)).unwrap();
    }
    writeln!(out, "    ];\n").unwrap();
    writeln!(out, "    pub const fn id(self) -> &'static str {{").unwrap();
    writeln!(out, "        match self {{").unwrap();
    for id in &source.message_order {
        writeln!(out, "            Self::{} => {id:?},", to_pascal_case(id)).unwrap();
    }
    writeln!(out, "        }}").unwrap();
    writeln!(out, "    }}").unwrap();
    writeln!(out, "}}\n").unwrap();

    writeln!(
        out,
        "#[allow(dead_code)]\npub const ALL: &[Key] = Key::ALL;\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn lookup(key: Key) -> String {{\n    bundle().format(key.id(), None, &[])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn lookup_for(lang: aurora_i18n::Language, key: Key) -> String {{\n    bundle().format_for(lang, key.id(), None, &[])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn t(key: Key) -> String {{\n    lookup(key)\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn text(lang: aurora_i18n::Language, key: Key) -> String {{\n    lookup_for(lang, key)\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn attr(key: Key, name: &str) -> String {{\n    bundle().format(key.id(), Some(name), &[])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn attr_for(lang: aurora_i18n::Language, key: Key, name: &str) -> String {{\n    bundle().format_for(lang, key.id(), Some(name), &[])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn one(key: Key, arg0: impl std::fmt::Display) -> String {{\n    bundle().format(key.id(), None, &[(\"arg0\", aurora_i18n::Arg::from(arg0.to_string()))])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn two(key: Key, arg0: impl std::fmt::Display, arg1: impl std::fmt::Display) -> String {{\n    bundle().format(key.id(), None, &[(\"arg0\", aurora_i18n::Arg::from(arg0.to_string())), (\"arg1\", aurora_i18n::Arg::from(arg1.to_string()))])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn three(key: Key, arg0: impl std::fmt::Display, arg1: impl std::fmt::Display, arg2: impl std::fmt::Display) -> String {{\n    bundle().format(key.id(), None, &[(\"arg0\", aurora_i18n::Arg::from(arg0.to_string())), (\"arg1\", aurora_i18n::Arg::from(arg1.to_string())), (\"arg2\", aurora_i18n::Arg::from(arg2.to_string()))])\n}}\n"
    )
    .unwrap();

    // Typed functions for every message value and attribute.
    for id in &source.message_order {
        let msg = &source.messages[id];
        if let Some(val) = &msg.value {
            let fn_name = to_snake_case(id);
            let pvars = plural_vars.get(&(id.clone(), None));
            emit_message_fns(&mut out, &fn_name, id, None, val, pvars);
        }
        for (attr, meta) in &msg.attributes {
            let fn_name = format!("{}_{}", to_snake_case(id), to_snake_case(attr));
            let pvars = plural_vars.get(&(id.clone(), Some(attr.clone())));
            emit_message_fns(&mut out, &fn_name, id, Some(attr), meta, pvars);
        }
    }

    out
}

fn emit_message_fns(
    out: &mut String,
    fn_name: &str,
    msg_id: &str,
    attr: Option<&str>,
    meta: &PatternMeta,
    plural_vars: Option<&BTreeSet<String>>,
) {
    let attr_expr = match attr {
        Some(a) => format!("Some({a:?})"),
        None => "None".to_string(),
    };
    if meta.var_order.is_empty() {
        writeln!(
            out,
            "#[allow(dead_code)]\npub fn {fn_name}() -> String {{\n    bundle().format({msg_id:?}, {attr_expr}, &[])\n}}\n"
        )
        .unwrap();
        writeln!(
            out,
            "#[allow(dead_code)]\npub fn {fn_name}_for(lang: aurora_i18n::Language) -> String {{\n    bundle().format_for(lang, {msg_id:?}, {attr_expr}, &[])\n}}\n"
        )
        .unwrap();
        return;
    }

    let mut params = Vec::new();
    let mut arg_pairs = Vec::new();
    let mut needs_lifetime = false;
    for var in &meta.var_order {
        let ident = rust_ident(&to_snake_case(var));
        let is_count = plural_vars.is_some_and(|set| set.contains(var));
        if is_count {
            params.push(format!("{ident}: i64"));
            arg_pairs.push(format!("({var:?}, aurora_i18n::Arg::from({ident}))"));
        } else {
            needs_lifetime = true;
            params.push(format!("{ident}: impl Into<aurora_i18n::Arg<'a>>"));
            arg_pairs.push(format!("({var:?}, {ident}.into())"));
        }
    }
    let generics = if needs_lifetime { "<'a>" } else { "" };
    let param_list = params.join(", ");
    let args_slice = arg_pairs.join(", ");

    writeln!(
        out,
        "#[allow(dead_code)]\npub fn {fn_name}{generics}({param_list}) -> String {{\n    bundle().format({msg_id:?}, {attr_expr}, &[{args_slice}])\n}}\n"
    )
    .unwrap();
    writeln!(
        out,
        "#[allow(dead_code)]\npub fn {fn_name}_for{generics}(lang: aurora_i18n::Language, {param_list}) -> String {{\n    bundle().format_for(lang, {msg_id:?}, {attr_expr}, &[{args_slice}])\n}}\n"
    )
    .unwrap();
}

fn to_pascal_case(id: &str) -> String {
    let mut out = String::new();
    for part in id.split(['-', '_']) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

fn to_snake_case(id: &str) -> String {
    let mut out = String::new();
    for ch in id.chars() {
        if ch == '-' {
            out.push('_');
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    rust_ident(&out)
}

fn rust_ident(name: &str) -> String {
    match name {
        "as" | "async" | "await" | "break" | "const" | "continue" | "crate" | "dyn" | "else"
        | "enum" | "extern" | "false" | "fn" | "for" | "if" | "impl" | "in" | "let" | "loop"
        | "match" | "mod" | "move" | "mut" | "pub" | "ref" | "return" | "self" | "Self"
        | "static" | "struct" | "super" | "trait" | "true" | "type" | "unsafe" | "use"
        | "where" | "while" => format!("r#{name}"),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn seed_valid(root: &Path) {
        for lang in LANGUAGES {
            let dir = root.join(lang);
            fs::create_dir_all(&dir).unwrap();
            let body = match lang {
                "zh-CN" => {
                    "-brand = Aurora\nhello = 你好，{ $name }\ncount = { $count } 个\n    .hint = 提示\n"
                }
                "ja" => {
                    "-brand = Aurora\nhello = こんにちは、{ $name }\ncount = { $count } 個\n    .hint = ヒント\n"
                }
                "ru" => {
                    "-brand = Aurora\nhello = Привет, { $name }\ncount = { $count ->\n    [one] { $count } штука\n    [few] { $count } штуки\n    [many] { $count } штук\n   *[other] { $count } штуки\n}\n    .hint = Подсказка\n"
                }
                _ => {
                    "-brand = Aurora\nhello = Hello, { $name }\ncount = { $count ->\n    [one] { $count } item\n   *[other] { $count } items\n}\n    .hint = Hint\n"
                }
            };
            fs::write(dir.join("common.ftl"), body).unwrap();
        }
    }

    #[test]
    fn valid_nine_language_catalogue_passes() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        let summary = validate_catalogue_dir(dir.path()).unwrap();
        assert_eq!(summary.languages, 9);
        assert_eq!(summary.components, vec!["common"]);
        assert_eq!(summary.total_messages, 2);
    }

    #[test]
    fn missing_message_in_one_language_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        fs::write(
            dir.path().join("de/common.ftl"),
            "-brand = Aurora\nhello = Hallo, { $name }\n",
        )
        .unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("de/common.ftl") && e.contains("missing message `count`")),
            "unexpected errors: {errs:?}"
        );
    }

    #[test]
    fn extra_message_in_one_language_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        let path = dir.path().join("fr/common.ftl");
        let mut s = fs::read_to_string(&path).unwrap();
        s.push_str("\norphan = Extra\n");
        fs::write(&path, s).unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("extra message `orphan`")),
            "unexpected errors: {errs:?}"
        );
    }

    #[test]
    fn mismatched_variable_name_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        let path = dir.path().join("es/common.ftl");
        let s = fs::read_to_string(&path).unwrap().replace("$name", "$user");
        fs::write(&path, s).unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("missing variable `$name`"))
                && errs
                    .iter()
                    .any(|e| e.contains("unexpected variable `$user`")),
            "unexpected errors: {errs:?}"
        );
    }

    #[test]
    fn missing_russian_plural_category_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        fs::write(
            dir.path().join("ru/common.ftl"),
            "-brand = Aurora\nhello = Привет, { $name }\ncount = { $count ->\n    [one] { $count } штука\n   *[other] { $count } штук\n}\n    .hint = Подсказка\n",
        )
        .unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("[few]")) && errs.iter().any(|e| e.contains("[many]")),
            "unexpected errors: {errs:?}"
        );
    }

    #[test]
    fn missing_plural_selector_in_plural_language_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        fs::write(
            dir.path().join("en/common.ftl"),
            "-brand = Aurora\nhello = Hello, { $name }\ncount = { $count } items\n    .hint = Hint\n",
        )
        .unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter().any(|e| e.contains("en/common.ftl")
                && e.contains("must select plural variants on `$count`")),
            "unexpected errors: {errs:?}"
        );
    }

    #[test]
    fn undefined_term_reference_fails() {
        let dir = tempdir().unwrap();
        seed_valid(dir.path());
        let path = dir.path().join("en/common.ftl");
        let s = fs::read_to_string(&path)
            .unwrap()
            .replace("Hello", "{ -missing-term }");
        fs::write(&path, s).unwrap();
        let errs = validate_catalogue_dir(dir.path()).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| e.contains("undefined term `-missing-term`")),
            "unexpected errors: {errs:?}"
        );
    }
}

use tree_sitter::{Language, Node, Parser, Tree};

/// One definition enclosing a matched line; `start` (1-based) is the identity — names alone collide on overloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub path: String,
    pub start: usize,
    pub end: usize,
}

/// Grammar plus the definition node kinds that name a scope, each with the field holding its name.
struct Lang {
    exts: &'static [&'static str],
    language: fn() -> Language,
    defs: &'static [(&'static str, &'static str)],
}

const JS_DEFS: &[(&str, &str)] = &[
    ("function_declaration", "name"), ("generator_function_declaration", "name"),
    ("class_declaration", "name"), ("method_definition", "name"), ("variable_declarator", "name"),
];
const TS_DEFS: &[(&str, &str)] = &[
    ("function_declaration", "name"), ("generator_function_declaration", "name"), ("function_signature", "name"),
    ("class_declaration", "name"), ("abstract_class_declaration", "name"), ("interface_declaration", "name"),
    ("method_definition", "name"), ("method_signature", "name"), ("abstract_method_signature", "name"),
    ("variable_declarator", "name"),
];

const LANGS: &[Lang] = &[
    Lang { exts: &["py", "pyi"], language: || tree_sitter_python::LANGUAGE.into(),
        defs: &[("function_definition", "name"), ("class_definition", "name")] },
    Lang { exts: &["js", "jsx", "mjs", "cjs"], language: || tree_sitter_javascript::LANGUAGE.into(), defs: JS_DEFS },
    Lang { exts: &["ts", "mts", "cts"], language: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(), defs: TS_DEFS },
    Lang { exts: &["tsx"], language: || tree_sitter_typescript::LANGUAGE_TSX.into(), defs: TS_DEFS },
    Lang { exts: &["go"], language: || tree_sitter_go::LANGUAGE.into(),
        defs: &[("function_declaration", "name"), ("method_declaration", "name"), ("type_spec", "name")] },
    Lang { exts: &["rs"], language: || tree_sitter_rust::LANGUAGE.into(),
        defs: &[("function_item", "name"), ("impl_item", "type"), ("trait_item", "name"), ("struct_item", "name"),
            ("enum_item", "name"), ("mod_item", "name")] },
    Lang { exts: &["java"], language: || tree_sitter_java::LANGUAGE.into(),
        defs: &[("class_declaration", "name"), ("interface_declaration", "name"), ("enum_declaration", "name"),
            ("record_declaration", "name"), ("method_declaration", "name"), ("constructor_declaration", "name")] },
];

fn lang_for(name: &str) -> Option<&'static Lang> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    LANGS.iter().find(|l| l.exts.contains(&ext.as_str()))
}

fn parse(lang: &Lang, src: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&(lang.language)()).ok()?;
    parser.parse(src, None)
}

fn def_name<'a>(lang: &Lang, node: Node, src: &'a str) -> Option<&'a str> {
    let field = lang.defs.iter().find(|(kind, _)| *kind == node.kind())?.1;
    // `const f = () => {}` names a scope; plain `const x = 1` does not.
    if node.kind() == "variable_declarator" {
        let value = node.child_by_field_name("value")?.kind();
        if !matches!(value, "arrow_function" | "function_expression" | "function" | "generator_function") { return None; }
    }
    node.child_by_field_name(field)?.utf8_text(src.as_bytes()).ok()
}

/// Scopes for a file whose extension has a grammar; `None` when the language is unsupported.
pub fn scopes_for_file(name: &str, src: &str, lines: &[usize]) -> Option<Vec<Option<Scope>>> {
    let lang = lang_for(name)?;
    let Some(tree) = parse(lang, src) else { return Some(vec![None; lines.len()]) };
    Some(lines.iter().map(|&line| innermost(lang, tree.root_node(), src, line.saturating_sub(1))).collect())
}

/// Innermost definition containing the 0-based `row`, as `Outer/inner`; `None` for top-level rows.
fn innermost(lang: &Lang, root: Node, src: &str, row: usize) -> Option<Scope> {
    let (mut node, mut names, mut best) = (root, Vec::new(), None);
    'descend: loop {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.start_position().row <= row && row <= child.end_position().row {
                if let Some(name) = def_name(lang, child, src) {
                    names.push(name);
                    best = Some(Scope { path: names.join("/"), start: child.start_position().row + 1, end: child.end_position().row + 1 });
                }
                node = child;
                continue 'descend;
            }
        }
        return best;
    }
}

fn collect_defs(lang: &Lang, node: Node, src: &str, names: &mut Vec<String>, out: &mut Vec<Scope>) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        let named = def_name(lang, child, src).map(|n| names.push(n.to_string())).is_some();
        if named { out.push(Scope { path: names.join("/"), start: child.start_position().row + 1, end: child.end_position().row + 1 }); }
        collect_defs(lang, child, src, names, out);
        if named { names.pop(); }
    }
}

/// Definitions matching `query` (`name`, `Outer/name`, optionally `@start`); `None` when the language is unsupported.
pub fn find_defs(name: &str, src: &str, query: &str) -> Option<Vec<Scope>> {
    let lang = lang_for(name)?;
    let (q, at) = match query.rsplit_once('@').map(|(q, n)| (q, n.parse::<usize>())) {
        Some((q, Ok(n))) => (q, Some(n)),
        _ => (query, None),
    };
    let mut all = Vec::new();
    if let Some(tree) = parse(lang, src) { collect_defs(lang, tree.root_node(), src, &mut Vec::new(), &mut all); }
    Some(all.into_iter()
        .filter(|s| s.path == q || s.path.ends_with(&format!("/{q}")))
        .filter(|s| at.map_or(true, |n| s.start == n))
        .collect())
}

#[allow(dead_code)] // pending: replaces the python3 AST subprocess in `ek patch`
/// True when tree-sitter recovered from at least one syntax error; `None` when the language is unsupported.
pub fn has_syntax_error(name: &str, src: &str) -> Option<bool> {
    let lang = lang_for(name)?;
    Some(parse(lang, src).map_or(false, |t| t.root_node().has_error()))
}

#[cfg(test)]
mod tests;

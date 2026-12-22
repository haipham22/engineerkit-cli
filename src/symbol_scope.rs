use tree_sitter::{Node, Parser, Tree};

/// One definition enclosing a matched line; `start` (1-based) is the identity — names alone collide on overloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub path: String,
    pub start: usize,
    pub end: usize,
}

fn parse_python(src: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into()).ok()?;
    parser.parse(src, None)
}

fn def_name<'a>(node: Node, src: &'a str) -> Option<&'a str> {
    match node.kind() {
        "function_definition" | "class_definition" => node.child_by_field_name("name")?.utf8_text(src.as_bytes()).ok(),
        _ => None,
    }
}

/// Scopes for a file whose extension has a grammar; `None` when the language is unsupported.
pub fn scopes_for_file(name: &str, src: &str, lines: &[usize]) -> Option<Vec<Option<Scope>>> {
    let ext = name.rsplit_once('.')?.1;
    matches!(ext, "py" | "pyi").then(|| enclosing_scopes(src, lines))
}

/// Innermost definition containing each 1-based `line`, as `Outer/inner`; `None` for module-level lines.
pub fn enclosing_scopes(src: &str, lines: &[usize]) -> Vec<Option<Scope>> {
    let Some(tree) = parse_python(src) else { return vec![None; lines.len()] };
    lines.iter().map(|&line| innermost(tree.root_node(), src, line.saturating_sub(1))).collect()
}

fn innermost(root: Node, src: &str, row: usize) -> Option<Scope> {
    let (mut node, mut names, mut best) = (root, Vec::new(), None);
    'descend: loop {
        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            if child.start_position().row <= row && row <= child.end_position().row {
                if let Some(name) = def_name(child, src) {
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

#[allow(dead_code)] // pending: replaces the python3 AST subprocess in `ek patch`
/// True when tree-sitter recovered from at least one syntax error.
pub fn has_syntax_error(src: &str) -> bool {
    parse_python(src).map_or(false, |t| t.root_node().has_error())
}

#[cfg(test)]
mod tests;

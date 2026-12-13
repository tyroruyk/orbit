//! Deterministic, AST-based symbol extraction.
//!
//! This is the local analogue of graphify's tree-sitter extraction stage: it reads
//! source files, parses them with tree-sitter, and emits symbols plus the raw
//! syntactic relationships between them (imports and calls). No LLM is involved,
//! so building the graph costs no tokens and never leaves the machine.
//!
//! Every edge this module produces is marked `Extracted` because it was read
//! directly out of the source. Cross-file *resolution* of those relationships
//! happens later, in `super::build`, and is where `Inferred` edges come from.

use tree_sitter::{Node, Parser, Query, QueryCursor, StreamingIterator};

/// Languages the extractor understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    Rust,
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Java,
    C,
    Cpp,
    CSharp,
}

impl Language {
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "rs" => Some(Language::Rust),
            "ts" | "mts" | "cts" => Some(Language::TypeScript),
            "tsx" => Some(Language::Tsx),
            "js" | "mjs" | "cjs" | "jsx" => Some(Language::JavaScript),
            "py" | "pyi" => Some(Language::Python),
            "java" => Some(Language::Java),
            "c" | "h" => Some(Language::C),
            "cc" | "cpp" | "cxx" | "hpp" | "hh" | "hxx" => Some(Language::Cpp),
            "cs" => Some(Language::CSharp),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::TypeScript => "typescript",
            Language::Tsx => "tsx",
            Language::JavaScript => "javascript",
            Language::Python => "python",
            Language::Java => "java",
            Language::C => "c",
            Language::Cpp => "cpp",
            Language::CSharp => "csharp",
        }
    }

    fn tree_sitter(self) -> tree_sitter::Language {
        match self {
            Language::Rust => tree_sitter_rust::LANGUAGE.into(),
            Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Language::Python => tree_sitter_python::LANGUAGE.into(),
            Language::Java => tree_sitter_java::LANGUAGE.into(),
            Language::C => tree_sitter_c::LANGUAGE.into(),
            Language::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Language::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        }
    }
}

/// What kind of thing a symbol is. Mirrors the vocabulary a developer expects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Interface,
    Struct,
    Enum,
    Trait,
    TypeAlias,
    Constant,
    Module,
}

impl SymbolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SymbolKind::Function => "function",
            SymbolKind::Method => "method",
            SymbolKind::Class => "class",
            SymbolKind::Interface => "interface",
            SymbolKind::Struct => "struct",
            SymbolKind::Enum => "enum",
            SymbolKind::Trait => "trait",
            SymbolKind::TypeAlias => "type",
            SymbolKind::Constant => "constant",
            SymbolKind::Module => "module",
        }
    }
}

/// A single definition found in a source file.
#[derive(Debug, Clone)]
pub struct Symbol {
    /// Simple name, e.g. `parse_ollama_stream_line`.
    pub name: String,
    /// Dotted path from the file root, e.g. `Tools::execute_tool`.
    pub qualified_name: String,
    pub kind: SymbolKind,
    /// 1-based line of the definition.
    pub line: usize,
    /// 1-based line where the definition's body ends.
    pub end_line: usize,
    /// Rendered signature, trimmed and capped.
    pub signature: String,
    /// The immediate lexical parent (`impl Foo`, `class Bar`, `module m`).
    pub parent: Option<String>,
}

impl Symbol {
    /// Stable identity for the symbol within a workspace.
    pub fn key(&self, file_path: &str) -> String {
        format!("sym:{file_path}::{}", self.qualified_name)
    }
}

/// A syntactic relationship read directly from the source.
#[derive(Debug, Clone)]
pub enum Relation {
    /// The file imports a module/path.
    Import { module: String },
    /// A symbol references another symbol by name (a call, mostly).
    ///
    /// `caller` is the qualified name of the enclosing symbol, when the call
    /// site sits inside one. It is what makes "who calls this?" answerable:
    /// without it the graph can only say which *file* holds the call.
    Call {
        target: String,
        caller: Option<String>,
    },
    /// A type implements or extends another type.
    Inherits { target: String },
}

/// Everything extracted from a single file.
#[derive(Debug, Clone, Default)]
pub struct FileSymbols {
    pub symbols: Vec<Symbol>,
    pub relations: Vec<Relation>,
}

/// Parse errors are tolerated: a file with one bad region still yields symbols for
/// the rest, which is far more useful than dropping the file entirely.
pub fn extract_from_source(language: Language, source: &str) -> FileSymbols {
    let mut result = FileSymbols::default();

    let mut parser = Parser::new();
    if parser.set_language(&language.tree_sitter()).is_err() {
        return result;
    }
    let Some(tree) = parser.parse(source, None) else {
        return result;
    };

    let root = tree.root_node();
    let text = source.as_bytes();

    match language {
        Language::Rust => extract_rust(root, text, &mut result),
        Language::TypeScript | Language::Tsx => {
            extract_ecmascript(root, text, &mut result);
        }
        Language::JavaScript => extract_ecmascript(root, text, &mut result),
        Language::Python => extract_python(root, text, &mut result),
        Language::Java => extract_c_family(root, text, Language::Java, &mut result),
        Language::C => extract_c_family(root, text, Language::C, &mut result),
        Language::Cpp => extract_c_family(root, text, Language::Cpp, &mut result),
        Language::CSharp => extract_c_family(root, text, Language::CSharp, &mut result),
    }

    result
}

/* -------------------------------------------------------------------------- */
/* Shared helpers                                                              */
/* -------------------------------------------------------------------------- */

fn node_text<'a>(node: Node<'_>, text: &'a [u8]) -> &'a str {
    std::str::from_utf8(&text[node.byte_range()]).unwrap_or("")
}

fn child_by_field<'a>(node: Node<'a>, field: &str) -> Option<Node<'a>> {
    node.child_by_field_name(field)
}

/// Collect the identifier-ish name of a node, preferring the `name` field.
fn node_name(node: Node<'_>, text: &[u8]) -> Option<String> {
    let target = child_by_field(node, "name").unwrap_or(node);
    let raw = node_text(target, text);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Build a signature from the first line(s) of a definition node.
fn signature_of(node: Node<'_>, text: &[u8], language: Language) -> String {
    let raw = node_text(node, text);
    let mut candidate = match language {
        Language::Python => {
            // Python's signature ends at the colon that opens the block.
            match raw.find(':') {
                Some(idx) => &raw[..idx + 1],
                None => raw,
            }
        }
        _ => {
            // Take up to the first `{` (or the whole thing if there is none).
            match raw.find('{') {
                Some(idx) => &raw[..idx],
                None => raw,
            }
        }
    };
    candidate = candidate.trim();
    let mut signature = String::new();
    for line in candidate.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !signature.is_empty() {
            signature.push(' ');
        }
        signature.push_str(line);
    }
    if signature.chars().count() > 200 {
        signature = signature.chars().take(200).collect::<String>() + "…";
    }
    signature
}

/// Run a tree-sitter query and return the captured nodes for each pattern index.
fn run_query<'a>(
    query: &Query,
    cursor: &mut QueryCursor,
    node: Node<'a>,
    source: &'a [u8],
) -> Vec<Vec<Node<'a>>> {
    let mut matches = Vec::new();
    let mut stream = cursor.matches(query, node, source);
    while let Some(m) = stream.next() {
        let mut captures = Vec::new();
        for capture in m.captures {
            captures.push(capture.node);
        }
        if !captures.is_empty() {
            matches.push(captures);
        }
    }
    matches
}

/* -------------------------------------------------------------------------- */
/* Rust                                                                        */
/* -------------------------------------------------------------------------- */

fn extract_rust(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        match kind {
            "function_item" => {
                let Some(name) = node_name(node, text) else {
                    continue;
                };
                let parent = rust_impl_parent(node, text);
                let symbol_kind = if parent.is_some() {
                    SymbolKind::Method
                } else {
                    SymbolKind::Function
                };
                push_symbol(
                    result,
                    Symbol {
                        name: name.clone(),
                        qualified_name: qualify(&name, parent.as_deref()),
                        kind: symbol_kind,
                        line: node.start_position().row + 1,
                        end_line: node.end_position().row + 1,
                        signature: signature_of(node, text, Language::Rust),
                        parent: parent.clone(),
                    },
                );
                // A trait's methods are `function_signature_item`, handled below.
            }
            "struct_item" | "union_item" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Struct,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Rust),
                            parent: None,
                        },
                    );
                }
            }
            "enum_item" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Enum,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Rust),
                            parent: None,
                        },
                    );
                }
            }
            "trait_item" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Trait,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Rust),
                            parent: None,
                        },
                    );
                }
            }
            "type_item" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::TypeAlias,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Rust),
                            parent: None,
                        },
                    );
                }
            }
            "const_item" | "static_item" => {
                // Only module-level constants are symbols; a `const` inside a
                // function body is local detail.
                if !is_module_level(node) {
                    continue;
                }
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Constant,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Rust),
                            parent: None,
                        },
                    );
                }
            }
            "mod_item" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name: name.clone(),
                            kind: SymbolKind::Module,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: format!("mod {name}"),
                            parent: None,
                        },
                    );
                }
            }
            "impl_item" => {
                // `impl Trait for Type` — the implemented trait is an inheritance edge.
                if let Some(trait_node) = child_by_field(node, "trait") {
                    let trait_name = node_text(trait_node, text).trim().to_string();
                    if !trait_name.is_empty() {
                        result
                            .relations
                            .push(Relation::Inherits { target: trait_name });
                    }
                }
            }
            "use_declaration" => {
                let module = node_text(node, text)
                    .trim_start_matches("use")
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .to_string();
                if !module.is_empty() {
                    result.relations.push(Relation::Import { module });
                }
            }
            _ => {}
        }
        for child in node.children(&mut node.walk()) {
            stack.push(child);
        }
    }

    extract_rust_calls(root, text, result);
}

fn qualify(name: &str, parent: Option<&str>) -> String {
    match parent {
        Some(parent) => format!("{parent}::{name}"),
        None => name.to_string(),
    }
}

/// Find the symbol that lexically encloses a node.
///
/// Used to attribute a call to the function containing it, so the graph can
/// answer "who calls this?" rather than only "which file calls this?". The
/// walk stops at the first enclosing function-like node, and the type name is
/// prepended when the function lives inside a class or `impl` block, matching
/// how the symbol itself is qualified.
fn enclosing_symbol(node: Node<'_>, text: &[u8]) -> Option<String> {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 6 {
            break;
        }
        if is_function_like(current.kind()) {
            let name = node_name(current, text)?;
            let parent = enclosing_type_name(current, text);
            return Some(qualify(&name, parent.as_deref()));
        }
        cursor = current.parent();
        depth += 1;
    }
    None
}

/// True when the node kind introduces a function body.
fn is_function_like(kind: &str) -> bool {
    matches!(
        kind,
        "function_item"
            | "function_declaration"
            | "function_definition"
            | "method_definition"
            | "method_declaration"
            | "generator_function_declaration"
            | "arrow_function"
            | "function_expression"
            | "class_method"
            | "function_definition_statement"
            | "decorated_definition"
    )
}

/// Find the type or class that encloses a node, if any.
fn enclosing_type_name(node: Node<'_>, text: &[u8]) -> Option<String> {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 4 {
            break;
        }
        match current.kind() {
            "impl_item" => {
                let target = child_by_field(current, "type").unwrap_or(current);
                let name = node_text(target, text).trim().to_string();
                if !name.is_empty() {
                    return Some(name);
                }
            }
            "class_definition" | "class_declaration" => {
                if let Some(name) = node_name(current, text) {
                    return Some(name);
                }
            }
            _ => {}
        }
        cursor = current.parent();
        depth += 1;
    }
    None
}

/// For a function inside an `impl` block, return the type name (`Foo`).
fn rust_impl_parent(node: Node<'_>, text: &[u8]) -> Option<String> {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 4 {
            break;
        }
        if current.kind() == "impl_item" {
            let target = child_by_field(current, "type").unwrap_or(current);
            let name = node_text(target, text).trim().to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
        cursor = current.parent();
        depth += 1;
    }
    None
}

fn extract_rust_calls(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let query_source = r#"
        (call_expression
          function: (identifier) @call)
        (call_expression
          function: (field_expression
            field: (field_identifier) @call))
        (call_expression
          function: (scoped_identifier
            name: (identifier) @call))
        (macro_invocation
          macro: (identifier) @call)
    "#;
    let Ok(query) = Query::new(&tree_sitter_rust::LANGUAGE.into(), query_source) else {
        return;
    };
    let mut cursor = QueryCursor::new();
    for captures in run_query(&query, &mut cursor, root, text) {
        for node in captures {
            let name = node_text(node, text).trim().to_string();
            if !name.is_empty() {
                let caller = enclosing_symbol(node, text);
                result.relations.push(Relation::Call {
                    target: name,
                    caller,
                });
            }
        }
    }
}

/* -------------------------------------------------------------------------- */
/* TypeScript / JavaScript                                                     */
/* -------------------------------------------------------------------------- */

fn extract_ecmascript(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "class_declaration" | "class" => {
                if let Some(name) = node_name(node, text) {
                    let parent = class_parent(node, text);
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, parent.as_deref()),
                            name,
                            kind: SymbolKind::Class,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent,
                        },
                    );
                    if let Some(heritage) = child_by_field(node, "superclass") {
                        let base = node_text(heritage, text).trim().to_string();
                        if !base.is_empty() {
                            result.relations.push(Relation::Inherits { target: base });
                        }
                    }
                }
            }
            "interface_declaration" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Interface,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent: None,
                        },
                    );
                }
            }
            "type_alias_declaration" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::TypeAlias,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent: None,
                        },
                    );
                }
            }
            "enum_declaration" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Enum,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent: None,
                        },
                    );
                }
            }
            "method_definition" => {
                // The TypeScript grammar can parse JSX conditional expressions as
                // `method_definition`, so require the node to really be inside a
                // class body before treating it as a method.
                if !is_in_class_body(node) {
                    continue;
                }
                if let Some(name) = node_name(node, text) {
                    let parent = class_parent(node, text);
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, parent.as_deref()),
                            name,
                            kind: SymbolKind::Method,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent,
                        },
                    );
                }
            }
            "function_declaration" | "generator_function_declaration" => {
                if let Some(name) = node_name(node, text) {
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind: SymbolKind::Function,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::TypeScript),
                            parent: None,
                        },
                    );
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                // Only module-level bindings are symbols. Local variables inside a
                // function body are implementation detail, and including them
                // swamps the graph with noise.
                if !is_module_level(node) {
                    continue;
                }
                for declarator in node.children(&mut node.walk()) {
                    if declarator.kind() != "variable_declarator" {
                        continue;
                    }
                    let Some(value) = child_by_field(declarator, "value") else {
                        continue;
                    };
                    let is_function = matches!(
                        value.kind(),
                        "arrow_function" | "function" | "function_expression"
                    );
                    let Some(name) = node_name(declarator, text) else {
                        continue;
                    };
                    let kind = if is_function {
                        SymbolKind::Function
                    } else {
                        SymbolKind::Constant
                    };
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, None),
                            name,
                            kind,
                            line: declarator.start_position().row + 1,
                            end_line: declarator.end_position().row + 1,
                            signature: signature_of(declarator, text, Language::TypeScript),
                            parent: None,
                        },
                    );
                }
            }
            "import_statement" => {
                let module = node_text(node, text)
                    .split_once("from")
                    .map(|(_, after)| after.trim().trim_end_matches(';').trim())
                    .unwrap_or("")
                    .trim_matches(|c| c == '\'' || c == '"')
                    .to_string();
                if !module.is_empty() {
                    result.relations.push(Relation::Import { module });
                }
            }
            _ => {}
        }
        for child in node.children(&mut node.walk()) {
            stack.push(child);
        }
    }

    extract_ecmascript_calls(root, text, result);
}

/// True when a declaration sits directly in a module/program body rather than
/// inside a function or block. Used to filter out local variables.
fn is_module_level(node: Node<'_>) -> bool {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 2 {
            break;
        }
        match current.kind() {
            "program" | "source_file" | "module" => return true,
            "statement_block" | "function_body" | "class_body" | "block" => return false,
            _ => {}
        }
        cursor = current.parent();
        depth += 1;
    }
    false
}

/// True when the node is directly inside a class body.
fn is_in_class_body(node: Node<'_>) -> bool {
    node.parent()
        .map(|parent| matches!(parent.kind(), "class_body"))
        .unwrap_or(false)
}

fn class_parent(node: Node<'_>, text: &[u8]) -> Option<String> {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 6 {
            break;
        }
        match current.kind() {
            "class_declaration" | "class" => {
                if let Some(name) = node_name(current, text) {
                    return Some(name);
                }
            }
            // A function body or statement block means we left the class.
            "function_body" | "statement_block" | "arrow_function" => return None,
            _ => {}
        }
        cursor = current.parent();
        depth += 1;
    }
    None
}

fn extract_ecmascript_calls(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let query_source = r#"
        (call_expression
          function: (identifier) @call)
        (call_expression
          function: (member_expression
            property: (property_identifier) @call))
    "#;
    let Ok(query) = Query::new(
        &tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        query_source,
    ) else {
        return;
    };
    let mut cursor = QueryCursor::new();
    for captures in run_query(&query, &mut cursor, root, text) {
        for node in captures {
            let name = node_text(node, text).trim().to_string();
            if !name.is_empty() {
                let caller = enclosing_symbol(node, text);
                result.relations.push(Relation::Call {
                    target: name,
                    caller,
                });
            }
        }
    }
}

/* -------------------------------------------------------------------------- */
/* Python                                                                      */
/* -------------------------------------------------------------------------- */

fn extract_python(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "function_definition" => {
                let Some(name) = node_name(node, text) else {
                    continue;
                };
                let parent = python_class_parent(node, text);
                push_symbol(
                    result,
                    Symbol {
                        qualified_name: qualify(&name, parent.as_deref()),
                        name,
                        kind: if parent.is_some() {
                            SymbolKind::Method
                        } else {
                            SymbolKind::Function
                        },
                        line: node.start_position().row + 1,
                        end_line: node.end_position().row + 1,
                        signature: signature_of(node, text, Language::Python),
                        parent,
                    },
                );
            }
            "class_definition" => {
                if let Some(name) = node_name(node, text) {
                    let parent = python_class_parent(node, text);
                    push_symbol(
                        result,
                        Symbol {
                            qualified_name: qualify(&name, parent.as_deref()),
                            name,
                            kind: SymbolKind::Class,
                            line: node.start_position().row + 1,
                            end_line: node.end_position().row + 1,
                            signature: signature_of(node, text, Language::Python),
                            parent,
                        },
                    );
                    if let Some(args) = child_by_field(node, "superclasses") {
                        let text_args = node_text(args, text).trim().trim_matches(['(', ')']);
                        for base in text_args.split(',') {
                            let base = base.trim();
                            if !base.is_empty() {
                                result.relations.push(Relation::Inherits {
                                    target: base.to_string(),
                                });
                            }
                        }
                    }
                }
            }
            "import_statement" => {
                let module = node_text(node, text)
                    .trim_start_matches("import")
                    .trim()
                    .trim_end_matches(';')
                    .trim()
                    .to_string();
                if !module.is_empty() {
                    result.relations.push(Relation::Import { module });
                }
            }
            "import_from_statement" => {
                let module = child_by_field(node, "module_name")
                    .map(|n| node_text(n, text).trim().to_string())
                    .unwrap_or_default();
                if !module.is_empty() {
                    result.relations.push(Relation::Import { module });
                }
            }
            _ => {}
        }
        for child in node.children(&mut node.walk()) {
            stack.push(child);
        }
    }

    extract_python_calls(root, text, result);
}

fn python_class_parent(node: Node<'_>, text: &[u8]) -> Option<String> {
    let mut cursor = node.parent();
    let mut depth = 0;
    while let Some(current) = cursor {
        if depth > 6 {
            break;
        }
        if current.kind() == "class_definition"
            && let Some(name) = node_name(current, text)
        {
            return Some(name);
        }
        cursor = current.parent();
        depth += 1;
    }
    None
}

fn extract_python_calls(root: Node<'_>, text: &[u8], result: &mut FileSymbols) {
    let query_source = r#"
        (call
          function: (identifier) @call)
        (call
          function: (attribute
            attribute: (identifier) @call))
    "#;
    let Ok(query) = Query::new(&tree_sitter_python::LANGUAGE.into(), query_source) else {
        return;
    };
    let mut cursor = QueryCursor::new();
    for captures in run_query(&query, &mut cursor, root, text) {
        for node in captures {
            let name = node_text(node, text).trim().to_string();
            if !name.is_empty() {
                let caller = enclosing_symbol(node, text);
                result.relations.push(Relation::Call {
                    target: name,
                    caller,
                });
            }
        }
    }
}

/* -------------------------------------------------------------------------- */
/* Shared post-processing                                                      */
/* -------------------------------------------------------------------------- */

fn push_symbol(result: &mut FileSymbols, symbol: Symbol) {
    // Deduplicate identical qualified names in one file (e.g. overloads seen twice).
    if result
        .symbols
        .iter()
        .any(|existing| existing.qualified_name == symbol.qualified_name)
    {
        return;
    }
    result.symbols.push(symbol);
}

/// Unified AST extractor for C-family & JVM/CLR languages (Java, C, C++, C#).
fn extract_c_family(root: Node<'_>, text: &[u8], language: Language, out: &mut FileSymbols) {
    fn walk(
        node: Node<'_>,
        text: &[u8],
        language: Language,
        parent: Option<&str>,
        out: &mut FileSymbols,
    ) {
        let kind = node.kind();
        let line = node.start_position().row + 1;
        let end_line = node.end_position().row + 1;

        // Imports / includes / usings
        if matches!(
            kind,
            "import_declaration" | "preproc_include" | "using_directive"
        ) {
            let raw = node_text(node, text)
                .trim()
                .trim_end_matches(';')
                .to_string();
            if !raw.is_empty() {
                out.relations.push(Relation::Import { module: raw });
            }
            return;
        }

        // Call expressions
        if matches!(
            kind,
            "method_invocation" | "call_expression" | "invocation_expression"
        ) {
            let callee = child_by_field(node, "name")
                .or_else(|| child_by_field(node, "function"))
                .map(|n| node_text(n, text).trim().to_string())
                .unwrap_or_default();
            let short = callee
                .rsplit(|c| c == '.' || c == ':' || c == '>')
                .next()
                .unwrap_or(&callee)
                .trim()
                .to_string();
            if !short.is_empty() {
                out.relations.push(Relation::Call {
                    target: short,
                    caller: parent.map(str::to_string),
                });
            }
        }

        // Symbol definitions
        let sym_kind = match kind {
            "class_declaration" | "class_specifier" | "record_declaration" => {
                Some(SymbolKind::Class)
            }
            "interface_declaration" => Some(SymbolKind::Interface),
            "struct_specifier" | "struct_declaration" => Some(SymbolKind::Struct),
            "enum_declaration" | "enum_specifier" => Some(SymbolKind::Enum),
            "namespace_definition" | "namespace_declaration" => Some(SymbolKind::Module),
            "method_declaration" | "constructor_declaration" => Some(SymbolKind::Method),
            "function_definition" => Some(if parent.is_some() {
                SymbolKind::Method
            } else {
                SymbolKind::Function
            }),
            _ => None,
        };

        let mut next_parent: Option<String> = parent.map(str::to_string);
        if let Some(sk) = sym_kind {
            let name = child_by_field(node, "name")
                .or_else(|| {
                    // C/C++ function_definition stores name inside declarator
                    child_by_field(node, "declarator")
                        .and_then(|d| child_by_field(d, "declarator").or(Some(d)))
                })
                .map(|n| {
                    let s = node_text(n, text).trim();
                    s.split('(')
                        .next()
                        .unwrap_or(s)
                        .rsplit("::")
                        .next()
                        .unwrap_or(s)
                        .trim_start_matches('*')
                        .trim()
                        .to_string()
                })
                .filter(|s| !s.is_empty());

            if let Some(name) = name {
                let qualified = match parent {
                    Some(p) => format!("{p}::{name}"),
                    None => name.clone(),
                };
                out.symbols.push(Symbol {
                    name,
                    qualified_name: qualified.clone(),
                    kind: sk,
                    line,
                    end_line,
                    signature: signature_of(node, text, language),
                    parent: parent.map(str::to_string),
                });
                next_parent = Some(qualified);
            }
        }

        let mut cursor = node.walk();
        for child in node.children(&mut cursor) {
            walk(child, text, language, next_parent.as_deref(), out);
        }
    }

    walk(root, text, language, None, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rust_functions_and_impl_methods() {
        let source = r#"
fn top_level() -> u32 { 1 }

struct Widget { size: u32 }

impl Widget {
    fn resize(&mut self, size: u32) { self.size = size; }
}
"#;
        let result = extract_from_source(Language::Rust, source);
        let names: Vec<&str> = result.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"top_level"));
        assert!(names.contains(&"Widget"));
        assert!(names.contains(&"resize"));

        let resize = result
            .symbols
            .iter()
            .find(|s| s.name == "resize")
            .expect("resize symbol");
        assert_eq!(resize.kind, SymbolKind::Method);
        assert_eq!(resize.parent.as_deref(), Some("Widget"));
        assert_eq!(resize.qualified_name, "Widget::resize");
    }

    #[test]
    fn extracts_rust_calls_and_uses() {
        let source = "use std::collections::HashMap;\nfn go() { helper(); other::thing(); }\n";
        let result = extract_from_source(Language::Rust, source);
        assert!(
            result
                .relations
                .iter()
                .any(|r| matches!(r, Relation::Import { module } if module.contains("HashMap")))
        );
        let calls: Vec<&str> = result
            .relations
            .iter()
            .filter_map(|r| match r {
                Relation::Call { target, .. } => Some(target.as_str()),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"helper"));
        assert!(calls.contains(&"thing"));
    }

    /// Find the recorded caller of the first call to `target`.
    fn caller_of(result: &FileSymbols, target: &str) -> Option<Option<String>> {
        result.relations.iter().find_map(|relation| match relation {
            Relation::Call {
                target: name,
                caller,
            } if name == target => Some(caller.clone()),
            _ => None,
        })
    }

    #[test]
    fn attributes_a_call_to_its_enclosing_function() {
        let source = "fn outer() { helper(); }\n";
        let result = extract_from_source(Language::Rust, source);
        let caller = caller_of(&result, "helper").expect("the call should be recorded");
        assert_eq!(caller.as_deref(), Some("outer"));
    }

    #[test]
    fn attributes_a_method_call_to_its_type() {
        let source = "struct S;\nimpl S {\n    fn run(&self) { helper(); }\n}\n";
        let result = extract_from_source(Language::Rust, source);
        let caller = caller_of(&result, "helper").expect("the call should be recorded");
        assert_eq!(caller.as_deref(), Some("S::run"));
    }

    #[test]
    fn attributes_a_call_at_the_top_level_to_no_caller() {
        let source = "helper();\n";
        let result = extract_from_source(Language::Rust, source);
        let caller = caller_of(&result, "helper").expect("the call should be recorded");
        assert_eq!(caller, None);
    }

    #[test]
    fn extracts_typescript_class_and_arrow_function() {
        let source = r#"
import { readFile } from "node:fs/promises";

export class Reader {
  async read(path: string): Promise<string> {
    return readFile(path, "utf8");
  }
}

const helper = (x: number) => x + 1;
"#;
        let result = extract_from_source(Language::TypeScript, source);
        let names: Vec<&str> = result.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Reader"));
        assert!(names.contains(&"read"));
        assert!(names.contains(&"helper"));

        let read = result.symbols.iter().find(|s| s.name == "read").unwrap();
        assert_eq!(read.kind, SymbolKind::Method);
        assert_eq!(read.parent.as_deref(), Some("Reader"));

        assert!(
            result
                .relations
                .iter()
                .any(|r| matches!(r, Relation::Import { module } if module == "node:fs/promises"))
        );
    }

    #[test]
    fn extracts_python_function_and_method() {
        let source = "import os\n\nclass Greeter:\n    def greet(self, name):\n        return helper(name)\n\ndef helper(x):\n    return x\n";
        let result = extract_from_source(Language::Python, source);
        let names: Vec<&str> = result.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Greeter"));
        assert!(names.contains(&"greet"));
        assert!(names.contains(&"helper"));

        let greet = result.symbols.iter().find(|s| s.name == "greet").unwrap();
        assert_eq!(greet.kind, SymbolKind::Method);
        assert_eq!(greet.parent.as_deref(), Some("Greeter"));
    }

    #[test]
    fn tolerates_syntax_errors() {
        let source = "fn broken( { \nfn good() {}\n";
        let result = extract_from_source(Language::Rust, source);
        assert!(result.symbols.iter().any(|s| s.name == "good"));
    }

    #[test]
    fn ignores_jsx_conditional_expressions() {
        // The TypeScript grammar parses JSX conditionals as `method_definition`.
        // They must not become symbols.
        let source = r#"
export function Widget({ value }: { value: number }) {
  return (
    <div className="x">
      {value
        ? formatBytes(value)
        : "empty"}
    </div>
  );
}
"#;
        let result = extract_from_source(Language::Tsx, source);
        assert!(result.symbols.iter().any(|s| s.name == "Widget"));
        assert!(
            !result.symbols.iter().any(|s| s.name == "value"),
            "JSX identifiers leaked into the symbol set"
        );
    }

    #[test]
    fn ignores_function_local_variables() {
        let source = r#"
export function outer() {
  const localThing = 1;
  let another = 2;
  return localThing + another;
}
export const topLevel = 3;
"#;
        let result = extract_from_source(Language::TypeScript, source);
        let names: Vec<&str> = result.symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"outer"));
        assert!(names.contains(&"topLevel"));
        assert!(!names.contains(&"localThing"));
        assert!(!names.contains(&"another"));
    }

    #[test]
    fn extracts_class_methods_from_class_body() {
        let source = r#"
export class Service {
  start(): void {}
  stop(): void {}
}
"#;
        let result = extract_from_source(Language::TypeScript, source);
        let methods: Vec<&str> = result
            .symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Method)
            .map(|s| s.name.as_str())
            .collect();
        assert!(methods.contains(&"start"));
        assert!(methods.contains(&"stop"));
    }
}

//! File structure from tree-sitter: the symbols of the active file, nested
//! by their ranges. Each language has a small query; a pattern a grammar
//! does not know is skipped rather than failing the whole query.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex};

use gpui_kit::component::highlighter::LanguageRegistry;
use streaming_iterator::StreamingIterator as _;
use tree_sitter::{Language, Parser, Query, QueryCursor};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Method,
    Class,
    Interface,
    Enum,
    Impl,
    Module,
    Constant,
    Variable,
    Field,
    Type,
    Heading,
    Other,
}

impl SymbolKind {
    /// Badge letter shown next to the symbol.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Function => "f",
            Self::Method => "m",
            Self::Class => "c",
            Self::Interface => "I",
            Self::Enum => "E",
            Self::Impl => "i",
            Self::Module => "M",
            Self::Constant => "C",
            Self::Variable => "v",
            Self::Field => "p",
            Self::Type => "T",
            Self::Heading => "#",
            Self::Other => "•",
        }
    }

    fn from_node_kind(kind: &str, nested_in_class: bool) -> Self {
        let k = kind;
        if k == "enum_constant" || k == "enum_entry" || k == "acl_declaration" {
            Self::Constant
        } else if k == "subroutine_declaration" || k == "macro_statement" {
            Self::Function
        } else if k == "tag_statement" {
            // Twig's {% block %}.
            Self::Module
        } else if k == "backend_declaration" || k == "probe_declaration" {
            Self::Class
        } else if k.contains("constructor") || k == "init_declaration" {
            Self::Method
        } else if k == "object_declaration" || k == "record_declaration" {
            Self::Class
        } else if k == "protocol_declaration" {
            Self::Interface
        } else if k.contains("impl") {
            Self::Impl
        } else if k.contains("method") {
            Self::Method
        } else if k.contains("function") || k.contains("arrow") || k == "variable_declarator" {
            if nested_in_class {
                Self::Method
            } else {
                Self::Function
            }
        } else if k.contains("interface") || k.contains("trait") {
            Self::Interface
        } else if k.contains("class") || k.contains("struct") || k.contains("union") {
            Self::Class
        } else if k.contains("enum") {
            Self::Enum
        } else if k.contains("mod") || k.contains("namespace") || k == "module" {
            Self::Module
        } else if k.contains("const") || k.contains("static") || k.contains("preproc_def") {
            Self::Constant
        } else if k.contains("field") || k.contains("property") || k.contains("pair") {
            Self::Field
        } else if k.contains("type") {
            Self::Type
        } else if k == "section" || k.contains("heading") {
            Self::Heading
        } else if k.contains("var") || k.contains("assignment") {
            Self::Variable
        } else {
            Self::Other
        }
    }
}

#[derive(Clone, Debug)]
pub struct Symbol {
    pub name: String,
    /// Parameters or other detail shown after the name.
    pub detail: String,
    pub kind: SymbolKind,
    pub depth: usize,
    /// Whole item.
    pub range: Range<usize>,
    /// Where the cursor goes when the symbol is picked.
    pub name_start: usize,
}

const RUST: &str = r#"
(function_item name: (identifier) @name) @item
(function_signature_item name: (identifier) @name) @item
(struct_item name: (type_identifier) @name) @item
(union_item name: (type_identifier) @name) @item
(enum_item name: (type_identifier) @name) @item
(trait_item name: (type_identifier) @name) @item
(impl_item type: (_) @name) @item
(mod_item name: (identifier) @name) @item
(const_item name: (identifier) @name) @item
(static_item name: (identifier) @name) @item
(type_item name: (type_identifier) @name) @item
(macro_definition name: (identifier) @name) @item
(field_declaration name: (field_identifier) @name) @item
(enum_variant name: (identifier) @name) @item
"#;

const GO: &str = r#"
(function_declaration name: (identifier) @name) @item
(method_declaration name: (field_identifier) @name) @item
(type_spec name: (type_identifier) @name) @item
(source_file (const_declaration (const_spec name: (identifier) @name) @item))
(source_file (var_declaration (var_spec name: (identifier) @name) @item))
(field_declaration name: (field_identifier) @name) @item
(method_elem name: (field_identifier) @name) @item
"#;

const JAVA: &str = r#"
(class_declaration name: (identifier) @name) @item
(interface_declaration name: (identifier) @name) @item
(enum_declaration name: (identifier) @name) @item
(record_declaration name: (identifier) @name) @item
(annotation_type_declaration name: (identifier) @name) @item
(method_declaration name: (identifier) @name) @item
(constructor_declaration name: (identifier) @name) @item
(field_declaration declarator: (variable_declarator name: (identifier) @name)) @item
(enum_constant name: (identifier) @name) @item
"#;

// The Kotlin grammar has no field names: a declaration's name is its only
// direct identifier child.
const KOTLIN: &str = r#"
(class_declaration (type_identifier) @name) @item
(object_declaration (type_identifier) @name) @item
(function_declaration (simple_identifier) @name) @item
(source_file (property_declaration (variable_declaration (simple_identifier) @name)) @item)
(class_body (property_declaration (variable_declaration (simple_identifier) @name)) @item)
(enum_entry (simple_identifier) @name) @item
"#;

// `class_declaration` covers class, struct, enum, actor and extension.
const SWIFT: &str = r#"
(class_declaration name: (type_identifier) @name) @item
(class_declaration name: (user_type (type_identifier) @name)) @item
(protocol_declaration name: (type_identifier) @name) @item
(function_declaration name: (simple_identifier) @name) @item
(protocol_function_declaration name: (simple_identifier) @name) @item
(init_declaration "init" @name) @item
(source_file (property_declaration name: (pattern bound_identifier: (simple_identifier) @name)) @item)
(class_body (property_declaration name: (pattern bound_identifier: (simple_identifier) @name)) @item)
(enum_entry name: (simple_identifier) @name) @item
"#;

const PYTHON: &str = r#"
(function_definition name: (identifier) @name) @item
(class_definition name: (identifier) @name) @item
(module (expression_statement (assignment left: (identifier) @name) @item))
"#;

const JAVASCRIPT: &str = r#"
(function_declaration name: (identifier) @name) @item
(generator_function_declaration name: (identifier) @name) @item
(class_declaration name: (_) @name) @item
(method_definition name: (_) @name) @item
(field_definition property: (_) @name) @item
(variable_declarator name: (identifier) @name value: [(arrow_function) (function_expression) (class)]) @item
(program (lexical_declaration (variable_declarator name: (identifier) @name) @item))
(program (export_statement (lexical_declaration (variable_declarator name: (identifier) @name) @item)))
"#;

const TYPESCRIPT_EXTRA: &str = r#"
(interface_declaration name: (_) @name) @item
(type_alias_declaration name: (_) @name) @item
(enum_declaration name: (_) @name) @item
(abstract_class_declaration name: (_) @name) @item
(function_signature name: (_) @name) @item
(method_signature name: (_) @name) @item
(abstract_method_signature name: (_) @name) @item
(public_field_definition name: (_) @name) @item
(property_signature name: (_) @name) @item
(internal_module name: (_) @name) @item
"#;

const PHP: &str = r#"
(namespace_definition name: (namespace_name) @name) @item
(function_definition name: (name) @name) @item
(class_declaration name: (name) @name) @item
(interface_declaration name: (name) @name) @item
(trait_declaration name: (name) @name) @item
(enum_declaration name: (name) @name) @item
(method_declaration name: (name) @name) @item
(property_declaration (property_element (variable_name) @name)) @item
(const_declaration (const_element (name) @name)) @item
(enum_case name: (name) @name) @item
"#;

const C: &str = r#"
(function_definition declarator: (function_declarator declarator: (_) @name)) @item
(function_definition declarator: (pointer_declarator declarator: (function_declarator declarator: (_) @name))) @item
(struct_specifier name: (type_identifier) @name body: (_)) @item
(union_specifier name: (type_identifier) @name body: (_)) @item
(enum_specifier name: (type_identifier) @name body: (_)) @item
(type_definition declarator: (type_identifier) @name) @item
(preproc_def name: (identifier) @name) @item
(preproc_function_def name: (identifier) @name) @item
"#;

const CPP_EXTRA: &str = r#"
(class_specifier name: (_) @name body: (_)) @item
(namespace_definition name: (_) @name) @item
(field_declaration declarator: (function_declarator declarator: (_) @name)) @item
"#;

const BASH: &str = r#"
(function_definition name: (word) @name) @item
"#;

const CSS: &str = r#"
(rule_set (selectors) @name) @item
(keyframes_statement (keyframes_name) @name) @item
(media_statement (keyword_query) @name) @item
(media_statement (feature_query) @name) @item
"#;

const HTML: &str = r#"
(element (start_tag (tag_name) @name)) @item
(script_element (start_tag (tag_name) @name)) @item
(style_element (start_tag (tag_name) @name)) @item
"#;

const SQL: &str = r#"
(create_table (object_reference) @name) @item
(create_view (object_reference) @name) @item
(create_function (object_reference) @name) @item
(create_index (identifier) @name) @item
(column_definition name: (_) @name) @item
"#;

const MARKDOWN: &str = r#"
(section (atx_heading heading_content: (_) @name)) @item
(section (setext_heading heading_content: (_) @name)) @item
"#;

const YAML: &str = r#"
(block_mapping_pair key: (_) @name) @item
"#;

const TOML: &str = r#"
(table (bare_key) @name) @item
(table (dotted_key) @name) @item
(table (quoted_key) @name) @item
(table_array_element (bare_key) @name) @item
(table_array_element (dotted_key) @name) @item
"#;

const JSON: &str = r#"
(pair key: (string) @name) @item
"#;

const TWIG: &str = r#"
(tag_statement (tag) @_tag (variable) @name (#eq? @_tag "block")) @item
(macro_statement (method) @name) @item
"#;

const LUA: &str = r#"
(function_declaration name: (_) @name) @item
(assignment_statement (variable_list name: (_) @name) (expression_list value: (function_definition))) @item
"#;

const VCL: &str = r#"
(subroutine_declaration (identifier) @name) @item
(backend_declaration (identifier) @name) @item
(probe_declaration (identifier) @name) @item
(acl_declaration (identifier) @name) @item
"#;

const MAKE: &str = r#"
(rule (targets) @name) @item
(variable_assignment name: (word) @name) @item
(define_directive name: (word) @name) @item
"#;

fn query_source(grammar: &str) -> Option<String> {
    Some(match grammar {
        "rust" => RUST.into(),
        "go" => GO.into(),
        "python" => PYTHON.into(),
        "java" => JAVA.into(),
        "kotlin" => KOTLIN.into(),
        "swift" => SWIFT.into(),
        "javascript" => JAVASCRIPT.into(),
        "typescript" | "tsx" => format!("{JAVASCRIPT}{TYPESCRIPT_EXTRA}"),
        "php" => PHP.into(),
        "c" => C.into(),
        "cpp" => format!("{C}{CPP_EXTRA}"),
        "bash" => BASH.into(),
        "css" | "scss" => CSS.into(),
        "html" => HTML.into(),
        "sql" => SQL.into(),
        "markdown" => MARKDOWN.into(),
        "yaml" => YAML.into(),
        "toml" => TOML.into(),
        "json" => JSON.into(),
        "make" => MAKE.into(),
        "twig" => TWIG.into(),
        "vcl" => VCL.into(),
        "lua" => LUA.into(),
        _ => return None,
    })
}

struct Compiled {
    language: Language,
    query: Query,
    item: u32,
    name: u32,
}

static CACHE: LazyLock<Mutex<HashMap<String, Option<Arc<Compiled>>>>> =
    LazyLock::new(Default::default);

/// Whether files of `grammar` have an outline: without one, their text is
/// not worth copying to look.
pub fn has_outline(grammar: &str) -> bool {
    query_source(grammar).is_some()
}

fn compiled(grammar: &str) -> Option<Arc<Compiled>> {
    let mut cache = CACHE.lock().unwrap();
    cache
        .entry(grammar.to_string())
        .or_insert_with(|| compile(grammar).map(Arc::new))
        .clone()
}

fn compile(grammar: &str) -> Option<Compiled> {
    let source = query_source(grammar)?;
    let language = LanguageRegistry::singleton().language(grammar)?.language?;
    // Keep only the patterns this grammar version accepts.
    let valid: Vec<&str> = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| match Query::new(&language, line) {
            Ok(_) => true,
            Err(err) => {
                log::debug!("outline pattern skipped for {grammar}: {line}: {err}");
                false
            }
        })
        .collect();
    if valid.is_empty() {
        return None;
    }
    let query = Query::new(&language, &valid.join("\n")).ok()?;
    let item = query.capture_index_for_name("item")?;
    let name = query.capture_index_for_name("name")?;
    Some(Compiled {
        language,
        query,
        item,
        name,
    })
}

fn one_line(text: &str, max: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max));
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(ch);
        if out.chars().count() >= max {
            out.push('…');
            break;
        }
    }
    out
}

/// Parses `text` and returns its symbols in document order, with depths.
/// The syntax tree of `text` in a grammar, for commands that go by syntax.
pub fn parse(grammar: &str, text: &str) -> Option<tree_sitter::Tree> {
    let language = LanguageRegistry::singleton().language(grammar)?.language?;
    let mut parser = Parser::new();
    parser.set_language(&language).ok()?;
    parser.parse(text, None)
}

/// The symbols around `offset`, outermost first: where the caret is.
pub fn enclosing(symbols: &[Symbol], offset: usize) -> Vec<usize> {
    symbols
        .iter()
        .enumerate()
        .filter(|(_, s)| s.range.start <= offset && offset < s.range.end)
        .map(|(ix, _)| ix)
        .collect()
}

pub fn outline(grammar: &str, text: &str) -> Vec<Symbol> {
    let Some(compiled) = compiled(grammar) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&compiled.language).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };

    let mut raw: Vec<(Range<usize>, usize, String, String, &'static str)> = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&compiled.query, tree.root_node(), text.as_bytes());
    while let Some(m) = matches.next() {
        let item = m.captures.iter().find(|c| c.index == compiled.item);
        let name = m.captures.iter().find(|c| c.index == compiled.name);
        let (Some(item), Some(name)) = (item, name) else {
            continue;
        };
        let node = item.node;
        let kind = node.kind();
        let name_text = &text[name.node.byte_range()];
        let label = if kind == "impl_item" {
            // "impl Display for Foo", up to the body.
            let head = &text[node.start_byte()..name.node.end_byte()];
            one_line(head, 80)
        } else {
            one_line(name_text, 80)
        };
        let detail = node
            .child_by_field_name("parameters")
            .map(|p| one_line(&text[p.byte_range()], 60))
            .unwrap_or_default();
        raw.push((
            node.byte_range(),
            name.node.start_byte(),
            label,
            detail,
            kind,
        ));
    }

    // Document order, outer items first when two start together.
    raw.sort_by(|a, b| a.0.start.cmp(&b.0.start).then(b.0.end.cmp(&a.0.end)));
    raw.dedup_by(|a, b| a.0 == b.0);

    let mut symbols = Vec::with_capacity(raw.len());
    let mut stack: Vec<(Range<usize>, SymbolKind)> = Vec::new();
    for (range, name_start, name, detail, node_kind) in raw {
        while stack.last().is_some_and(|(r, _)| r.end <= range.start) {
            stack.pop();
        }
        let in_class = stack.last().is_some_and(|(_, k)| {
            matches!(
                k,
                SymbolKind::Class | SymbolKind::Impl | SymbolKind::Interface
            )
        });
        let kind = SymbolKind::from_node_kind(node_kind, in_class);
        symbols.push(Symbol {
            name,
            detail,
            kind,
            depth: stack.len(),
            range: range.clone(),
            name_start,
        });
        stack.push((range, kind));
    }
    symbols
}

/// A `describe`/`it`/`test` call in a JavaScript or TypeScript test file.
#[derive(Clone, Debug)]
pub struct TestCall {
    pub function: String,
    pub name: String,
    pub range: Range<usize>,
}

/// The test calls of a JavaScript/TypeScript file, outer ones first.
pub fn js_test_calls(grammar: &str, text: &str) -> Vec<TestCall> {
    const QUERY: &str = "(call_expression function: [(identifier) @fn (member_expression object: (identifier) @fn)] \
                         arguments: (arguments . [(string) (template_string)] @name)) @call";
    let Some(language) = LanguageRegistry::singleton()
        .language(grammar)
        .and_then(|l| l.language)
    else {
        return Vec::new();
    };
    let Ok(query) = Query::new(&language, QUERY) else {
        return Vec::new();
    };
    let (Some(fn_ix), Some(name_ix), Some(call_ix)) = (
        query.capture_index_for_name("fn"),
        query.capture_index_for_name("name"),
        query.capture_index_for_name("call"),
    ) else {
        return Vec::new();
    };
    let mut parser = Parser::new();
    if parser.set_language(&language).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(text, None) else {
        return Vec::new();
    };
    let mut calls = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, tree.root_node(), text.as_bytes());
    while let Some(m) = matches.next() {
        let capture = |ix: u32| m.captures.iter().find(|c| c.index == ix).map(|c| c.node);
        let (Some(function), Some(name), Some(call)) =
            (capture(fn_ix), capture(name_ix), capture(call_ix))
        else {
            continue;
        };
        let function = &text[function.byte_range()];
        if !matches!(function, "describe" | "it" | "test" | "suite" | "context") {
            continue;
        }
        let quoted = &text[name.byte_range()];
        let name = quoted
            .get(1..quoted.len().saturating_sub(1))
            .unwrap_or(quoted);
        calls.push(TestCall {
            function: function.to_string(),
            name: name.to_string(),
            range: call.byte_range(),
        });
    }
    calls.sort_by(|a, b| {
        a.range
            .start
            .cmp(&b.range.start)
            .then(b.range.end.cmp(&a.range.end))
    });
    calls.dedup_by(|a, b| a.range == b.range);
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_symbols_around_the_caret() {
        let text = "mod m {\n    impl A {\n        fn f() {\n            x();\n        }\n    }\n}\nfn g() {}\n";
        let symbols = outline("rust", text);
        let names = |offset| {
            enclosing(&symbols, offset)
                .into_iter()
                .map(|ix| symbols[ix].name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(text.find("x()").unwrap()), ["m", "impl A", "f"]);
        assert_eq!(names(text.find("fn g").unwrap() + 4), ["g"]);
        // After the last symbol, nothing.
        assert!(names(text.len()).is_empty());
    }

    #[test]
    fn rust_outline_nests_impl_methods() {
        let text =
            "struct A { x: i32 }\nimpl A {\n    fn new() -> Self { A { x: 0 } }\n}\nfn main() {}\n";
        let symbols = outline("rust", text);
        let names: Vec<_> = symbols.iter().map(|s| (s.name.as_str(), s.depth)).collect();
        assert_eq!(
            names,
            vec![("A", 0), ("x", 1), ("impl A", 0), ("new", 1), ("main", 0)]
        );
        assert_eq!(symbols[3].kind, SymbolKind::Method);
        assert_eq!(symbols[4].detail, "()");
    }

    #[test]
    fn python_outline() {
        let text = "X = 1\nclass A:\n    def f(self, y):\n        pass\n";
        let symbols = outline("python", text);
        let names: Vec<_> = symbols.iter().map(|s| (s.name.as_str(), s.depth)).collect();
        assert_eq!(names, vec![("X", 0), ("A", 0), ("f", 1)]);
        assert_eq!(symbols[2].kind, SymbolKind::Method);
    }

    fn names(grammar: &str, text: &str) -> Vec<(String, usize, SymbolKind)> {
        outline(grammar, text)
            .into_iter()
            .map(|s| (s.name, s.depth, s.kind))
            .collect()
    }

    #[test]
    fn java_kotlin_swift_outlines() {
        use SymbolKind::*;
        let java = "class Cart {\n  private int total;\n  Cart() {}\n  void add(String s) {}\n  enum Kind { A }\n}\n";
        assert_eq!(
            names("java", java),
            vec![
                ("Cart".into(), 0, Class),
                ("total".into(), 1, Field),
                ("Cart".into(), 1, Method),
                ("add".into(), 1, Method),
                ("Kind".into(), 1, Enum),
                ("A".into(), 2, Constant),
            ]
        );
        let kotlin = "class Cart {\n  val total = 0\n  fun add(x: Int) { val local = 1 }\n}\nobject Single\nfun top() {}\n";
        assert_eq!(
            names("kotlin", kotlin),
            vec![
                ("Cart".into(), 0, Class),
                ("total".into(), 1, Field),
                ("add".into(), 1, Method),
                ("Single".into(), 0, Class),
                ("top".into(), 0, Function),
            ]
        );
        let swift = "class CartTests: XCTestCase {\n  var total = 0\n  init() {}\n  func testTotal() { let x = 1 }\n}\nprotocol Shop { func f() }\nfunc top() {}\n";
        assert_eq!(
            names("swift", swift),
            vec![
                ("CartTests".into(), 0, Class),
                ("total".into(), 1, Field),
                ("init".into(), 1, Method),
                ("testTotal".into(), 1, Method),
                ("Shop".into(), 0, Interface),
                ("f".into(), 1, Method),
                ("top".into(), 0, Function),
            ]
        );
    }

    #[test]
    fn finds_js_test_calls() {
        let text = "describe('cart', () => {\n  it('adds items', () => {});\n  test.only(`totals`, () => {});\n});\nfoo('x');\n";
        let calls = js_test_calls("typescript", text);
        let names: Vec<_> = calls
            .iter()
            .map(|c| (c.function.as_str(), c.name.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("describe", "cart"),
                ("it", "adds items"),
                ("test", "totals")
            ]
        );
    }

    #[test]
    fn every_language_compiles_some_patterns() {
        for grammar in [
            "rust",
            "go",
            "python",
            "javascript",
            "typescript",
            "tsx",
            "php",
            "c",
            "cpp",
            "bash",
            "css",
            "html",
            "sql",
            "markdown",
            "yaml",
            "toml",
            "json",
            "make",
            "java",
            "kotlin",
            "swift",
        ] {
            assert!(
                compiled(grammar).is_some(),
                "no outline query for {grammar}"
            );
        }
    }

    #[test]
    fn outlines_twig_and_vcl() {
        crate::grammars::register();
        let names = |grammar: &str, text: &str| -> Vec<(String, SymbolKind)> {
            outline(grammar, text)
                .into_iter()
                .map(|s| (s.name, s.kind))
                .collect()
        };
        assert_eq!(
            names("twig", crate::grammars::tests::TWIG_SAMPLE),
            [
                ("content".to_string(), SymbolKind::Module),
                ("button".to_string(), SymbolKind::Function)
            ]
        );
        let vcl = names("vcl", crate::grammars::tests::VCL_SAMPLE);
        assert_eq!(
            vcl,
            [
                ("default".to_string(), SymbolKind::Class),
                ("purge".to_string(), SymbolKind::Constant),
                ("vcl_recv".to_string(), SymbolKind::Function),
                ("vcl_backend_response".to_string(), SymbolKind::Function),
            ]
        );
    }

    #[test]
    fn outlines_lua() {
        let text = "local M = {}\n\nfunction M.setup(opts)\n  return opts\nend\n\nlocal function helper() end\n\nlocal run = function() end\n\nreturn M\n";
        let names: Vec<String> = outline("lua", text).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["M.setup", "helper", "run"]);
    }
}

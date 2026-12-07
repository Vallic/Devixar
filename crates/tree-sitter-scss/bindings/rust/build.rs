// Vendored by Devixar from tree-sitter-scss 1.0.0 (tree-sitter-grammars/tree-sitter-scss at
// eb69c8f), MIT (LICENSE: the repository's, added after that release). The one change: the flag
// below only where the compiler takes it, as MSVC's cl.exe fails on it (error D8021).
fn main() {
    let src_dir = std::path::Path::new("src");

    let mut c_config = cc::Build::new();
    c_config.flag_if_supported("-Wno-unused-parameter");
    c_config.std("c11").include(src_dir);

    let parser_path = src_dir.join("parser.c");
    c_config.file(&parser_path);
    println!("cargo:rerun-if-changed={}", parser_path.to_str().unwrap());

    let scanner_path = src_dir.join("scanner.c");
    c_config.file(&scanner_path);
    println!("cargo:rerun-if-changed={}", scanner_path.to_str().unwrap());

    c_config.compile("tree-sitter-scss");
}

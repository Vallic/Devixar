fn main() {
    let src = std::path::Path::new("src");
    cc::Build::new()
        .include(src)
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-but-set-variable")
        .flag_if_supported("-Wno-trigraphs")
        .file(src.join("parser.c"))
        .file(src.join("scanner.c"))
        .compile("tree-sitter-dockerfile");
    println!("cargo:rerun-if-changed=src");
}

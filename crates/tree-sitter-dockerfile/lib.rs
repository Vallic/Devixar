//! The Dockerfile grammar from <https://github.com/camdencheek/tree-sitter-dockerfile>
//! (commit 971acdd), MIT licensed. Its published crate links an older
//! tree-sitter than Devixar's, and a build can hold only one, so the
//! generated parser is kept here and built on `tree-sitter-language`.

use tree_sitter_language::LanguageFn;

extern "C" {
    fn tree_sitter_dockerfile() -> *const ();
}

pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_dockerfile) };

pub const HIGHLIGHTS_QUERY: &str = include_str!("queries/highlights.scm");

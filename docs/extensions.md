# Extensions

An extension is a folder in `~/.config/devixar/extensions/` with an
`extension.toml`. It can add or extend languages (same format as
[`assets/languages.toml`](../assets/languages.toml)), and add tasks and
docsets. Restart to load changes. The Settings window lists the loaded
extensions.

```toml
name = "laravel"
description = "Artisan tasks and Laravel documentation"

# Extends the built-in PHP language: an extra docset and a preferred server.
[[language]]
id = "php"
docsets = ["laravel"]
servers = [
    { command = "phpactor", args = ["language-server"], install = "composer global require phpactor/phpactor" },
]

# A new language whose server is one program per platform.
[[language]]
id = "mylang"
extensions = ["my"]
servers = [
    { command = "mylang-ls", install = ["brew install mylang-ls", "cargo install mylang-ls"], install_help = "see https://example.com/mylang-ls", download = { url = "https://github.com/example/mylang-ls/releases/latest/download/{asset}", assets = { linux-x86_64 = "mylang-ls-linux-x64", macos-aarch64 = "mylang-ls-macos", windows-x86_64 = "mylang-ls.exe" } } },
]

[[task]]
name = "artisan migrate"
command = "php artisan migrate"
key = "ctrl-alt-m"
```

A server's `install` is one command or a list; the Install button runs the
first whose program is on the computer. `install_help` is shown for
installing by hand. `download` is for a server released as a single
program: `{asset}` in `url` becomes the asset for this computer, keyed
`os-arch` as Rust names them (`linux-x86_64`, `linux-aarch64`,
`macos-x86_64`, `macos-aarch64`, `windows-x86_64`), and
`devixar --install-server NAME` downloads it. Archives (zip, tar) are not
unpacked. `wait_for_index = true` holds completion back while the server
reports work in progress (indexing), for a server that answers wrongly in
the meantime, as intelephense does.

A `[[language]]` with the id of a built-in language is merged into it:
lists (file extensions, docsets, servers) are extended, with the
extension's servers first so they win, and other fields are replaced when
the extension sets them. A `[[task]]` takes the same fields as in
[`.devixar/tasks.toml`](tasks.md#project-tasks).

A new language needs a tree-sitter grammar the editor knows; without one it
still gets tasks, a language server and docs, just no highlighting.
Extensions that run code (WASM) are planned.

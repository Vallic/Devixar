# Languages

## Syntax highlighting

Highlighting uses tree-sitter. Supported: PHP, JavaScript, TypeScript/TSX,
Python, Go, Rust, Java, Kotlin, Swift, C, C++, C#, Ruby (and ERB), Bash, SQL,
CSS, SCSS, Sass, HTML, Twig (with the HTML around its tags), XML, JSON, YAML, TOML,
Markdown, Terraform/HCL, VCL (Varnish), Lua, Zig, Scala, Elixir, GraphQL,
Protobuf, Svelte, CMake, Makefile, Dockerfile/Containerfile (with the shell
in `RUN`), nginx, INI (php.ini, systemd units, Podman Quadlet files), `.env`
and diffs.

The built-in language definitions are in
[`assets/languages.toml`](../assets/languages.toml).
[Extensions](extensions.md) can add languages or extend these.

## File associations

Drupal's `.module`, `.install`, `.inc`, `.theme` and `.profile` files are
PHP. Your own file associations go in Settings → Editor, or in
`settings.toml` (like VS Code's `files.associations`):

```toml
[file_associations]
"*.tpl" = "html"
"Jenkinsfile" = "kotlin"
```

## Language servers

Autocomplete, hover docs, go to definition, find usages, rename,
quick fixes, diagnostics and formatting come from language servers,
started on demand when a file opens. Completion is Ctrl+Space, quick
documentation Ctrl+Q, go to definition Ctrl+B, F12 or Ctrl+click; the
rest is in [The editor](editor.md#language-features). Without a server for
the language, none of these work: opening the first file shows a notice
in [Notifications](editor.md#notifications) with a button that installs
the server.

The Install button (in the notice, and in Settings → Language Servers)
runs the first install command whose tool is on this computer (npm, pipx,
brew, dnf, apt, …) in a terminal tab. In Settings, the button beside it
copies that command, to run it yourself (with `sudo`, in another terminal,
on another machine). A server that is released as a
single program, such as marksman, Devixar downloads itself when no package
manager has it:

```sh
devixar --install-server marksman
```

It goes in `~/.local/share/devixar/servers/bin/` (on macOS and Windows,
see [where files are kept](settings.md#where-files-are-kept)). When no
command can run here, the notice and Settings show how to install the
server by hand, without a button.

On Linux and macOS, one script installs the servers of several languages
at once, with the tools they need first (Node, Go, pipx, Ruby, Composer,
rustup) from your package manager (brew, dnf, apt, pacman or zypper):

```sh
devixar --install-script php javascript python > install.sh
sh install.sh
```

Without languages it covers all of them. It skips servers that are
already installed, asks for your password only for system packages, puts
npm's global packages in `~/.local` when the system's Node keeps them where
only root writes, and lists at the end what failed and what to install by
hand. The setup's **Save Script** writes the same script for the languages
picked there.

Install the ones you need; the editor finds them on `PATH`, in Devixar's
own servers folder, and in `~/.cargo/bin`, `~/go/bin`, `~/.local/bin`,
npm/Composer global folders, bun, deno and nvm. Find Action → "Language
Servers: Status" shows what is found and how to install what is missing;
the Settings window lists the servers with their status too.

| Language | Server | Install |
| --- | --- | --- |
| PHP | intelephense (or phpactor) | `npm install -g intelephense` |
| JavaScript, TypeScript | typescript-language-server, or TypeScript 7's own (`tsc --lsp`) | `npm install -g typescript-language-server typescript` |
| Python | basedpyright (or pyright, pylsp) | `pipx install basedpyright` or `pip install --user basedpyright` |
| Go | gopls | `go install golang.org/x/tools/gopls@latest` |
| Rust | rust-analyzer | `rustup component add rust-analyzer` |
| C, C++ | clangd | `sudo dnf install clang-tools-extra` / `sudo apt install clangd` / `sudo pacman -S clang` |
| Bash | bash-language-server | `npm install -g bash-language-server` |
| SQL | sqls | `go install github.com/sqls-server/sqls@latest` |
| CSS, HTML, JSON | vscode-langservers-extracted | `npm install -g vscode-langservers-extracted` |
| YAML | yaml-language-server | `npm install -g yaml-language-server` |
| TOML | taplo | `cargo install taplo-cli --locked --features lsp` |
| Markdown | marksman | `brew install marksman`, or Devixar downloads it from the [releases](https://github.com/artempyanykh/marksman/releases) |
| Java | jdtls | `brew install jdtls`, or unpack a [milestone](https://download.eclipse.org/jdtls/milestones/) and put `bin/jdtls` on `PATH` (Java 21+) |
| Kotlin | kotlin-lsp (or kotlin-language-server) | `brew install JetBrains/utils/kotlin-lsp`, or the [releases](https://github.com/Kotlin/kotlin-lsp/releases) |
| Swift | sourcekit-lsp | comes with the [Swift toolchain](https://www.swift.org/install/) |
| SCSS, Sass | some-sass-language-server (SCSS also vscode-css-language-server) | `npm install -g some-sass-language-server` (Node.js 20+) |
| Twig | twiggy-language-server | `npm install -g twiggy-language-server` |
| Dockerfile | docker-langserver | `npm install -g dockerfile-language-server-nodejs` |
| nginx | nginx-language-server | `pipx install nginx-language-server` |
| XML | lemminx | from the [vscode-xml releases](https://github.com/redhat-developer/vscode-xml/releases) |
| Ruby | ruby-lsp (or solargraph) | `gem install ruby-lsp` |
| Terraform | terraform-ls | `brew install hashicorp/tap/terraform-ls`, or from [releases.hashicorp.com](https://releases.hashicorp.com/terraform-ls/) |
| C# | csharp-ls | `dotnet tool install --global csharp-ls` |
| Lua, Zig, Elixir | lua-language-server, zls, elixir-ls | `brew install …` or `sudo pacman -S …`, or their GitHub releases |
| Scala | metals | `cs install metals` |
| GraphQL | graphql-lsp | `npm install -g graphql-language-service-cli` |
| Protobuf | buf | `go install github.com/bufbuild/buf/cmd/buf@latest` |
| CMake | neocmakelsp | `cargo install neocmakelsp` |
| Svelte | svelteserver | `npm install -g svelte-language-server` |

Where a language lists more than one server, the first one found is used;
if it will not start, the next one found is tried. An
[extension](extensions.md) can add a server and put it first.

typescript-language-server needs TypeScript's `tsserver`, which TypeScript 7
no longer has. With TypeScript 7 installed, Devixar uses TypeScript's own
language server instead (`tsc --lsp --stdio`), and the status bar shows
`tsc`.

bash-language-server is told to read shell files only (`.sh`, `.bash`,
`.zsh`, `.ksh` and your [file associations](#file-associations) for Bash).
On its own it reads `.inc` files too, which in a PHP project are PHP.

A server that will not start is ended. When none of a language's servers
starts, Notifications says why.

### Idle windows

A window left in the background for 30 minutes stops its language servers,
and starts them again when you come back to it; its status bar says so
meanwhile. They hold a lot of memory: rust-analyzer several gigabytes on a
large project, intelephense about one on a Drupal site. Settings → Language
Servers changes the time (`idle_servers_minutes`); 0 never stops them.

intelephense is told about Drupal's PHP file types (`.module`, `.install`,
`.theme`, …) and your [file associations](#file-associations), so they are
indexed too, and about the PHP version the project requires.

With intelephense, choosing a class, function or constant from completion
adds its `use` line, and Alt+Enter on a name already typed offers
"Import App\Entity\Order" for each class of that name. On a fully
qualified name, such as `\Drupal\commerce_order\Entity\Order::load($id)`,
Alt+Enter offers to import it: the `use` line is added and the name becomes
`Order` there and everywhere else the file writes it in full (not in
strings or comments). If the file already imports the class, the names are
only shortened; if another class of that short name is imported or declared,
nothing is offered. The first time it
opens a project, intelephense indexes all of it, `vendor` included, which
takes a few minutes for a large Drupal site; the status bar shows its
progress, and completion starts when it is done. (intelephense, asked for
completions during that first indexing, would answer nothing until
restarted.) Later starts reuse the index.

## Schemas for YAML and JSON

With yaml-language-server and vscode-json-language-server installed, YAML
and JSON files get completion, hover and checks from their schema:
Drupal's `*.services.yml`, `*.routing.yml`, `*.info.yml`,
`*.libraries.yml` and `*.permissions.yml`, Symfony's `config/services.yaml`
and routes, `composer.json`, `package.json`, `docker-compose.yml`, GitHub
workflows, DDEV's `config.yaml` and hundreds more. The schemas come from
[SchemaStore](https://www.schemastore.org); its catalog is downloaded once
and refreshed weekly. Symfony's YAML tags (`!tagged_iterator`, `!php/const`,
…) are accepted. The status bar shows the schema of the open file.

Your own schemas, a URL or a file in the project, with the files they are
for:

```toml
[schemas]
"https://example.com/my-config.schema.json" = ["config/app/*.yaml"]
"schemas/pipeline.json" = ["pipelines/*.yml"]
```

`schema_store = false` turns SchemaStore off.

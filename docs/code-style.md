# Code style

Code style covers indentation, line length, trailing spaces, the final
newline, and the formatter that Reformat runs.

## Commands

| Command | Keys |
| --- | --- |
| Reformat code (file, or the selected lines) | Ctrl+Alt+L |
| Optimize imports | Ctrl+Alt+O |
| Auto-indent lines | Ctrl+Alt+I |
| Comment line / block | Ctrl+/ / Ctrl+Shift+/ |

They are in the editor's right-click menu too.

## Where it is set

Settings → Code Style sets it for all projects; `.devixar/code_style.toml`
in a project (project menu → "Project Code Style…") overrides it, and
`.editorconfig` files are read too. The order, last wins: the language's
default, your settings, `.editorconfig`, the project file.

The project file:

```toml
[default]
indent_size = 4
max_line_length = 120
trim_trailing_whitespace = true
insert_final_newline = true
format_on_save = true  # Reformat on Ctrl+S (not on autosave)

[php]
preset = "drupal"      # or psr12, pint, symfony, wordpress, php-cs-fixer
[go]
preset = "goimports"
[javascript]
formatter = "npx prettier --write ${file}"
```

In [`settings.toml`](settings.md) the same sections are under `code_style`:

```toml
[code_style.default]
trim_trailing_whitespace = true
insert_final_newline = true

[code_style.php]
preset = "drupal"         # phpcbf with Drupal's rules, 2 spaces, 80 columns
```

A new project file starts from the project's JetBrains code style when
`.idea/codeStyles` has one.

## Presets and formatters

Presets: `drupal`, `psr12`, `pint`, `symfony`, `wordpress`, `php-cs-fixer`,
`gofmt`, `goimports`, `rustfmt`, `black`, `ruff`, `prettier`, `clang-format`,
`shfmt`, `ktlint`, `swift-format` and `sqlfluff`. A preset's formatter is
taken from the project's `vendor/bin` or `node_modules/.bin` when it has
one, or run inside DDEV. Without a formatter, Reformat asks the language
server.

`formatter` sets a command of your own that formats the file in place:
`${file}` is its absolute path, `${rel}` its path in the project.

## Framework formatters

A [framework](tasks.md#frameworks)'s own formatter is the default for its PHP
files when the project has it installed: Pint for Laravel, `drupal/coder`
for Drupal, the WordPress Coding Standards for WordPress, PHP CS Fixer for
Symfony (with the project's `.php-cs-fixer.dist.php`, else the `@Symfony`
rules). The project file and `.editorconfig` still win.

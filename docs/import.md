# Importing settings

Settings → Import brings your setup over from JetBrains IDEs and VS Code
(also VSCodium, Code - OSS and Cursor): theme, fonts, editor options, code
style, file associations and your own shortcuts. You see a preview before
anything is written; it also notes what can't be carried over.

What is imported ends up in the usual places: [`settings.toml`](settings.md)
and [`keymap.toml`](keymap.md#your-own-shortcuts).

Related:

- A project's code style file (`.devixar/code_style.toml`) starts from the
  project's JetBrains code style when `.idea/codeStyles` has one; see
  [Code style](code-style.md).
- `preset = "vscode"` in `keymap.toml` adds VS Code's shortcuts (Ctrl+P,
  Ctrl+Shift+P, …) to the default ones; see [Keymap](keymap.md).

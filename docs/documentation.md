# Offline documentation

Language and framework documentation from [DevDocs](https://devdocs.io):
downloaded once, then searched and read locally, and refreshed in the
background.

## Using it

Open the Documentation tool window (Alt+8, or the book icon on the right).
The first time, it offers the docsets for the supported languages; choose
"Download recommended" or pick them one by one. Alt+8 in the editor looks up
the word under the cursor. An entry opens at its own heading; "Whole page"
shows the rest of the page it is on.

In a project with a recognized [framework](tasks.md#frameworks), the panel
ranks the framework's docsets after the language's, and offers them first
for download. [Extensions](extensions.md) can add docsets to a language.

## Searching the web

Under the results, "Search the web" has buttons for the official
references of the open file's language and the project's frameworks: PHP
Manual, MDN, Python Docs, Go Packages, Rust std and docs.rs, Drupal API,
Symfony, WordPress Developer, Laravel API and more. They open your browser
on the search text, for what the offline docs do not have.

## Docsets per language

Settings → Documentation → Languages shows the docsets each language uses
and lets you replace them, as `language = docset, docset`:

```toml
[docs.languages]
php = ["php", "symfony"]
javascript = ["javascript", "dom", "node", "jquery"]
```

They rank first in the results for files of that language and are offered
by "Download recommended". Names are DevDocs slugs as on devdocs.io;
`symfony` means the newest `symfony~X.Y`.

## Per project

`.devixar/docs.toml` in a project (Find Action → "Edit Project
Documentation Settings", or Settings → Documentation → This project)
names the docsets the project uses and adds its own web searches, such as
a team wiki or a vendor's API:

```toml
docsets = ["laravel", "tailwindcss"]

[[web]]
name = "Team wiki"
url = "https://wiki.example.com/search?q={query}"
```

`{query}` is replaced by the search text. The file can be committed with
the project.

## Storage and updates

Docsets live in `~/.local/share/devixar/docs/` (on macOS and Windows, see
[where files are kept](settings.md#where-files-are-kept)). Installed docsets
are checked against DevDocs every `update_interval_days` (7 by default) and
re-downloaded when DevDocs publishes a new build.

The `[docs]` part of [`settings.toml`](settings.md):

```toml
[docs]
auto_update = true
update_interval_days = 7
catalog_url = "https://devdocs.io/docs.json"
documents_url = "https://documents.devdocs.io"

[docs.languages]          # see Docsets per language
```

Documentation content is © its respective authors, as listed by DevDocs.

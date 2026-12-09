# Contributing

Thanks for helping with Devixar. Bugs go in
[Issues](https://github.com/Vallic/Devixar/issues); questions and ideas in
[Discussions](https://github.com/Vallic/Devixar/discussions); security
problems privately, as [SECURITY.md](SECURITY.md) says.

For a bug, say what you did, what you expected and what happened, with the
version (Settings → About), the system, and the language or project type.
Run `RUST_LOG=devixar=info devixar` in a terminal for a log to attach.

## Before a larger change

Open an issue or a discussion first, so the approach is agreed before the
work. A language, server, docset, task or command of your own may need no
change to Devixar at all: an [extension](docs/extensions.md) can add it, and
others can install it from Settings → Extensions.

## Building

The [README](README.md#install) lists the system packages; then:

```sh
cargo run -- [FOLDER | FILE]
```

[Architecture](docs/architecture.md) is the map of the code. The UI is
[GPUI](https://www.gpui.rs/) through [GPUI Kit](https://gpui-kit.com),
pinned to one version in `Cargo.toml`: its API still changes between
versions, so an update of it is a change of its own.

## Pull requests

Open them against `develop`, the default branch; `main` only takes releases
([Releasing](docs/releasing.md)). CI runs these on Linux, macOS and Windows,
so run them first:

```sh
cargo fmt
cargo clippy -- -D warnings
cargo test
```

Some tests need programs or the network and only run when asked:
`cargo test -- --ignored` (rust-analyzer, DevDocs downloads).

Along with the code:

- **Changelog**: a user-visible change gets a note under `## [Unreleased]`
  in [CHANGELOG.md](CHANGELOG.md), under Added, Changed, Fixed or Removed.
  Write it for people using Devixar: the notes are what the app shows with
  an update.
- **Docs**: change the page in [docs/](docs/README.md) that describes what
  you changed. The website is built from `docs/` and the README; check its
  links with
  `cargo run --manifest-path site/Cargo.toml -- --out _site --strict`.
- **Tests** for what can be tested without a window. For the UI, describe
  what you tried, or add a screenshot.
- **Dependencies**: say why one is needed. A grammar has to work with the
  `tree-sitter` version GPUI Kit uses, as Cargo allows only one.

Keep a pull request to one change; several small ones are reviewed sooner
than one large one.

## License

Devixar is licensed under GPL-3.0-or-later. By contributing, you agree that
your contribution is licensed under it too. Code taken from elsewhere keeps
its license: say where it comes from, and make sure that license allows it.

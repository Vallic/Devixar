# Security

## Reporting a vulnerability

Report it privately on GitHub: the repository's **Security** tab →
**Report a vulnerability**
([new advisory](https://github.com/Vallic/Devixar/security/advisories/new)).
Please don't open a public issue or discussion for it.

Say what an attacker could do, on which version and system, and the steps
or a project that shows it. The report stays private between you and the
maintainers until a fixed release is out; then it's published as an
advisory, with your name if you want it there.

## Supported versions

Fixes go into the next release; there are no backports. Use the latest
release from the [Releases page](https://github.com/Vallic/Devixar/releases),
which Devixar offers itself ([Updates](docs/updates.md)). Dev builds are
replaced by every push to `develop` and are not supported.

## What counts

Anything that lets someone else act with your permissions without your say,
for example:

- An update, or a download that claims to be one, installed without a valid
  signature from the release key (`packaging/minisign.pub`).
- The local connections for Claude Code and Gemini CLI
  ([AI agents](docs/ai-agents.md)) used without their token: by another
  user or program on the computer, or by a web page.
- Text that runs a command or changes a file when it's only shown: a file
  opened in the editor or a preview, terminal output, a language server's
  or an agent's message, a link.
- Installing an extension from a URL running anything before you use it.

## What a project or extension may do

A project Devixar has not been told to trust opens in restricted mode
([Trusted projects](docs/trusted-projects.md)): its language servers, Git,
tasks, formatter commands, the debugger and its `databases.toml` don't run
until you trust it. Anything of the project's that runs in restricted mode
anyway is worth a report.

A trusted project runs the way building it does:

- Language servers start when you open a file, and some run the project's
  code (rust-analyzer runs build scripts, for example).
- `.devixar/` files in the project are the project's settings: its tasks
  run when you run them, and the formatter in `.devixar/code_style.toml`
  runs on Reformat, or on Ctrl+S with `format_on_save`. A formatter from
  the project's `vendor/bin` or `node_modules/.bin` is preferred to one on
  `PATH`.

Your own setup runs in any project:

- Extensions run commands as you, including their hooks when files are
  opened, edited or saved ([Extensions](docs/extensions.md)). Install only
  ones you trust.
- Coding agents you start work with your permissions; what they may change
  is theirs to ask ([AI agents](docs/ai-agents.md)).
- The terminal is your shell: a prompt that shows Git status runs Git in
  the project, as it would in any terminal.

## Checking a download

Every release file has a minisign signature beside it, `<file>.minisig`:

```sh
minisign -Vm Devixar-0.2.0-x86_64.AppImage -p packaging/minisign.pub
```

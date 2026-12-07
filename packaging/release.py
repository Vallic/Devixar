#!/usr/bin/env python3
"""Prepares a release of Devixar: one command instead of hand edits (docs/releasing.md).

    packaging/release.py patch      the next patch version, 0.1.2 -> 0.1.3 (or: minor, major)
    packaging/release.py 0.2.0      that version
    packaging/release.py            shows where things stand; changes nothing
    packaging/release.py --sync     writes the changelog's links and the release list again
    packaging/release.py --check    that the files agree with each other (CI runs it); with
                                    --release, also that they are ready to be released

Preparing sets the version in Cargo.toml and Cargo.lock, makes the changelog's unreleased notes
the section "## [X.Y.Z] - <today>", and writes what follows from the changelog's headings: the
links at its end, and the release list in the AppStream metainfo, which software centers show.
Nothing is committed: look at the diff, then commit it.

Needs Python 3.9 or later and nothing else; git, when it is there, says which versions are out.
"""

import argparse
import datetime
import os
import re
import subprocess
import sys
from pathlib import Path

CARGO = "Cargo.toml"
LOCK = "Cargo.lock"
CHANGELOG = "CHANGELOG.md"
METAINFO = "packaging/linux/dev.devixar.Devixar.metainfo.xml"
UNRELEASED = "Unreleased"
STEPS = ("patch", "minor", "major")
# Keep a Changelog's order, for a kind of change a section doesn't have yet.
KINDS = ["Added", "Changed", "Deprecated", "Removed", "Fixed", "Security"]
# Windows Installer's limits; the release workflow refuses more.
LIMITS = (255, 255, 65535)

VERSION = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
FIELD = re.compile(r'^(?P<key>name|version|repository)\s*=\s*"(?P<value>[^"]*)"')
HEADING = re.compile(r"^## \[(?P<name>[^\]]+)\](?:\s+-\s+(?P<date>\S+))?\s*$")
LINK = re.compile(r"^\[(?P<label>[^\]]+)\]:\s+\S")
RELEASES = re.compile(r"^(?P<indent>[ \t]*)<releases>.*?</releases>[ \t]*$", re.S | re.M)
RELEASE = re.compile(r'<release\s+version="(?P<version>[^"]+)"\s+date="(?P<date>[^"]+)"')


class Problem(Exception):
    """Something to tell whoever runs this; `file` is where it is."""

    def __init__(self, message, file=None):
        super().__init__(message)
        self.file = file


# Versions


def parse_version(text):
    """(major, minor, patch) of "X.Y.Z", or None."""
    match = VERSION.match(text)
    return tuple(int(part) for part in match.groups()) if match else None


def show(version):
    return ".".join(str(part) for part in version)


def wanted_version(wanted, current, log):
    """The version to prepare: a step from Cargo.toml's (`current`), or the one named."""
    if wanted in STEPS:
        if log.section(show(current)) is None:
            raise Problem(
                f"Cargo.toml is at {show(current)}, which the changelog has no release for: "
                f"name the version, as in `packaging/release.py {show(current)}`"
            )
        major, minor, patch = current
        version = {
            "major": (major + 1, 0, 0),
            "minor": (major, minor + 1, 0),
            "patch": (major, minor, patch + 1),
        }[wanted]
    else:
        version = parse_version(wanted)
        if version is None:
            raise Problem(
                f"'{wanted}' is no version: it reads X.Y.Z, numbers only (the Windows installer "
                "takes nothing else); or say patch, minor or major"
            )
    if any(part > limit for part, limit in zip(version, LIMITS)):
        raise Problem(f"{show(version)} is beyond Windows Installer's limits (255.255.65535)")
    if version < current:
        raise Problem(f"{show(version)} is older than Cargo.toml's {show(current)}")
    return version


# Cargo.toml and Cargo.lock


def package_lines(text):
    """(line number, match) of the name, version and repository in Cargo.toml's [package]."""
    found = {}
    table = None
    for number, line in enumerate(text.split("\n")):
        if line.strip().startswith("["):
            table = line.strip()
        elif table == "[package]":
            match = FIELD.match(line)
            if match:
                found.setdefault(match["key"], (number, match))
    return found


def read_package(text):
    found = package_lines(text)
    for key in ("name", "version"):
        if key not in found:
            raise Problem(f'[package] has no {key} = "…" line', CARGO)
    package = {key: match["value"] for key, (_, match) in found.items()}
    if parse_version(package["version"]) is None:
        raise Problem(f"the version must be X.Y.Z, not '{package['version']}'", CARGO)
    return package


def with_package_version(text, version):
    """Cargo.toml with that version in [package]; every other line as it was."""
    number, match = package_lines(text)["version"]
    lines = text.split("\n")
    line = lines[number]
    lines[number] = line[: match.start("value")] + version + line[match.end("value") :]
    return "\n".join(lines)


def lock_entry(name):
    return re.compile(
        r'(\[\[package\]\]\nname = "' + re.escape(name) + r'"\nversion = ")([^"]+)(")'
    )


def lock_version(text, name):
    found = lock_entry(name).findall(text)
    if len(found) != 1:
        raise Problem(f"expected one package named {name}, found {len(found)}", LOCK)
    return found[0][1]


def with_lock_version(text, name, version):
    """Cargo.lock as cargo writes it for that version of the package."""
    lock_version(text, name)
    return lock_entry(name).sub(lambda match: match[1] + version + match[3], text)


# The changelog


def trimmed(lines):
    """Without the blank lines at either end."""
    start, end = 0, len(lines)
    while start < end and not lines[start].strip():
        start += 1
    while end > start and not lines[end - 1].strip():
        end -= 1
    return lines[start:end]


class Section:
    """A "## [name] - date" heading and the lines under it."""

    def __init__(self, name, date=None, body=None):
        self.name = name
        self.date = date
        self.body = body or []

    @property
    def version(self):
        return parse_version(self.name)

    def heading(self):
        return f"## [{self.name}]" + (f" - {self.date}" if self.date else "")

    def has_notes(self):
        return any(line.strip() and not line.startswith("### ") for line in self.body)


class Changelog:
    def __init__(self, intro, sections, other_links, found_links):
        self.intro = intro
        self.sections = sections
        # Link definitions at the end that aren't a release's: kept as they are.
        self.other_links = other_links
        # The releases' links as the file has them; `links` is what they should be.
        self.found_links = found_links

    def section(self, name):
        return next((section for section in self.sections if section.name == name), None)

    def releases(self):
        """The sections of versions, newest first."""
        return [section for section in self.sections if section.version]

    def links(self, repository):
        releases = self.releases()
        if not releases or not repository:
            return []
        newest = releases[0].name
        return [f"[{UNRELEASED}]: {repository}/compare/v{newest}...HEAD"] + [
            f"[{section.name}]: {repository}/releases/tag/v{section.name}" for section in releases
        ]

    def render(self, repository):
        out = list(self.intro)
        for section in self.sections:
            out += ["", section.heading()]
            if section.body:
                out += [""] + section.body
        links = self.other_links + self.links(repository)
        if links:
            out += [""] + links
        return "\n".join(out) + "\n"


def parse_changelog(text):
    lines = text.split("\n")
    # The link definitions at the end: the releases' are written again from the headings.
    end = len(lines)
    while end > 0 and (not lines[end - 1].strip() or LINK.match(lines[end - 1])):
        end -= 1
    other_links, found_links = [], []
    for line in lines[end:]:
        match = LINK.match(line)
        if match and (match["label"] == UNRELEASED or parse_version(match["label"])):
            found_links.append(line.rstrip())
        elif match:
            other_links.append(line.rstrip())

    intro, sections, current = [], [], None
    for number, line in enumerate(lines[:end], 1):
        if not line.startswith("## "):
            (intro if current is None else current.body).append(line)
            continue
        match = HEADING.match(line)
        if match is None or not (match["name"] == UNRELEASED or parse_version(match["name"])):
            raise Problem(
                f'line {number}: a heading reads "## [X.Y.Z] - YYYY-MM-DD" or '
                f'"## [{UNRELEASED}]", not "{line.strip()}"',
                CHANGELOG,
            )
        name = match["name"]
        if match["date"] and not DATE.match(match["date"]):
            raise Problem(f"line {number}: the date reads YYYY-MM-DD, not '{match['date']}'", CHANGELOG)
        if any(section.name == name for section in sections):
            raise Problem(f"line {number}: there are two sections for [{name}]", CHANGELOG)
        if name == UNRELEASED and sections:
            raise Problem(f"line {number}: [{UNRELEASED}] goes above the releases", CHANGELOG)
        current = Section(name, match["date"])
        sections.append(current)
    for section in sections:
        section.body = trimmed(section.body)
    while intro and not intro[-1].strip():
        intro.pop()
    return Changelog(intro, sections, other_links, found_links)


def order_problem(log):
    """What is wrong with the releases' order, if something is: they go newest first."""
    releases = log.releases()
    for newer, older in zip(releases, releases[1:]):
        if newer.version <= older.version:
            return f"[{newer.name}] is above [{older.name}]: releases go newest first"
    return None


def split_kinds(body):
    """A section's lines as (lead, [(kind, lines)]): what is above its first "### ", and each kind's."""
    lead, kinds = [], []
    for line in body:
        if line.startswith("### "):
            kinds.append((line[4:].strip(), []))
        elif kinds:
            kinds[-1][1].append(line)
        else:
            lead.append(line)
    return trimmed(lead), [(kind, trimmed(lines)) for kind, lines in kinds]


def merged(older, newer):
    """The notes of `older` with those of `newer` after them, kind by kind."""
    lead, kinds = split_kinds(older)
    more_lead, more_kinds = split_kinds(newer)
    if more_lead:
        lead = lead + ([""] if lead else []) + more_lead
    for kind, lines in more_kinds:
        for index, (name, existing) in enumerate(kinds):
            if name.lower() == kind.lower():
                kinds[index] = (name, existing + lines)
                break
        else:
            # A kind this section didn't have: where Keep a Changelog has it, unknown ones last.
            rank = KINDS.index(kind) if kind in KINDS else len(KINDS)
            index = next(
                (i for i, (name, _) in enumerate(kinds) if name in KINDS and KINDS.index(name) > rank),
                len(kinds),
            )
            kinds.insert(index, (kind, lines))
    out = list(lead)
    for kind, lines in kinds:
        out += ([""] if out else []) + [f"### {kind}"] + ([""] + lines if lines else [])
    return out


# The AppStream metainfo


def listed_releases(xml):
    """(version, date) of the metainfo's releases, in its order."""
    block = RELEASES.search(xml)
    if block is None:
        raise Problem("no <releases> element", METAINFO)
    return [(match["version"], match["date"]) for match in RELEASE.finditer(block[0])]


def with_releases(xml, releases):
    """The metainfo with its <releases> written again: one line per (version, date)."""
    block = RELEASES.search(xml)
    if block is None:
        raise Problem("no <releases> element", METAINFO)
    if "<description" in block[0]:
        raise Problem(
            "its releases have descriptions, which this script would drop: it writes versions and dates",
            METAINFO,
        )
    indent = block["indent"]
    lines = [f"{indent}<releases>"]
    lines += [f'{indent}  <release version="{version}" date="{date}"/>' for version, date in releases]
    lines.append(f"{indent}</releases>")
    return xml[: block.start()] + "\n".join(lines) + xml[block.end() :]


def dated_releases(log):
    return [(section.name, section.date) for section in log.releases() if section.date]


# git


def released_on_origin(root, version):
    """Whether the version's tag exists, here or on origin: True, False, or None when git can't say.

    A release's tag is made when its draft is published, so the tag is what "out" means.
    """
    tag = f"refs/tags/v{version}"
    env = {**os.environ, "GIT_TERMINAL_PROMPT": "0"}
    env.setdefault("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")

    def git(*arguments):
        try:
            return subprocess.run(
                ["git", "-C", str(root), *arguments],
                capture_output=True,
                text=True,
                timeout=20,
                env=env,
            ).returncode
        except (OSError, subprocess.TimeoutExpired):
            return None

    if git("rev-parse", "-q", "--verify", tag) == 0:
        return True
    # Not fetched, or not there: origin knows. 2 is ls-remote's "no such ref".
    code = git("ls-remote", "--exit-code", "--tags", "origin", tag)
    return {0: True, 2: False}.get(code) if code is not None else None


# The files


class Files:
    """The four files a release touches, read once."""

    def __init__(self, root):
        self.root = Path(root)
        self.text = {}
        for name in (CARGO, LOCK, CHANGELOG, METAINFO):
            try:
                self.text[name] = (self.root / name).read_text(encoding="utf-8")
            except OSError as error:
                raise Problem(f"can't read it: {error.strerror}", name) from error
        self.package = read_package(self.text[CARGO])
        self.version = parse_version(self.package["version"])
        self.repository = self.package.get("repository", "").rstrip("/").removesuffix(".git")
        self.log = parse_changelog(self.text[CHANGELOG])

    def write(self, changed):
        """Writes the files whose text differs; returns their names."""
        written = []
        for name, text in changed.items():
            if text != self.text[name]:
                (self.root / name).write_text(text, encoding="utf-8")
                written.append(name)
        return written

    def generated(self):
        """The changelog and the metainfo as the changelog's sections make them."""
        return {
            CHANGELOG: self.log.render(self.repository),
            METAINFO: with_releases(self.text[METAINFO], dated_releases(self.log)),
        }


def prepare(root, wanted, today, released=released_on_origin):
    """Makes the files those of release `wanted`, a version or a step: (version, files changed)."""
    files = Files(root)
    log = files.log
    current = files.version
    version = wanted_version(wanted, current, log)
    name = show(version)

    unreleased = log.section(UNRELEASED)
    target = log.section(name)
    # The notes that are in no release yet.
    notes = unreleased.body if unreleased is not None and unreleased.has_notes() else None

    # A version with a section was prepared before: whether it is out decides what its section
    # is, a release's record or notes that can still change.
    if log.section(show(current)) is not None:
        out = released(files.root, show(current))
        if out is None:
            raise Problem(
                f"git can't say whether {show(current)} is out (no connection to origin?): "
                "run this again when it can, or `git fetch --tags` first"
            )
        if out and version == current:
            raise Problem(
                f"{name} is released already (tag v{name}): the next one is "
                "`packaging/release.py patch`, or minor, major, or a version"
            )
        if not out and version != current:
            raise Problem(
                f"{show(current)} isn't out yet (no tag v{show(current)}): publish its draft first. "
                f"To add the new notes to it instead, run `packaging/release.py {show(current)}`; "
                f"to release it as {name}, change its heading in {CHANGELOG} and run this again"
            )

    if target is None:
        if notes is None:
            raise Problem(
                f"there are no notes for {name}: write them under `## [{UNRELEASED}]` at the top",
                CHANGELOG,
            )
        target = Section(name, body=list(notes))
    elif notes is not None:
        # Prepared before, and changes came after: they are this release's too.
        target.body = merged(target.body, notes)
    if not target.has_notes():
        raise Problem(f"[{name}] has no notes: a release needs some", CHANGELOG)
    target.date = today

    log.sections = [target] + [s for s in log.sections if s is not target and s is not unreleased]
    problem = order_problem(log)
    if problem:
        raise Problem(problem, CHANGELOG)

    changed = {
        CARGO: with_package_version(files.text[CARGO], name),
        LOCK: with_lock_version(files.text[LOCK], files.package["name"], name),
        **files.generated(),
    }
    return name, files.write(changed)


def sync(root):
    """Writes the changelog's links and the metainfo's releases again. Returns the files changed."""
    files = Files(root)
    problem = order_problem(files.log)
    if problem:
        raise Problem(problem, CHANGELOG)
    return files.write(files.generated())


def check(root, release):
    """The problems with the files as they are; `release`: also with releasing them."""
    problems = []

    def problem(message, file):
        problems.append(Problem(message, file))

    files = Files(root)
    log = files.log
    current = show(files.version)

    locked = lock_version(files.text[LOCK], files.package["name"])
    if locked != current:
        problem(f"it has {files.package['name']} {locked}, Cargo.toml {current}: run `cargo check`", LOCK)

    order = order_problem(log)
    if order:
        problem(order, CHANGELOG)
    for section in log.releases():
        if not section.date:
            problem(f"[{section.name}] has no date: its heading reads \"## [{section.name}] - YYYY-MM-DD\"", CHANGELOG)
    releases = log.releases()
    if releases and releases[0].version > files.version:
        newest = releases[0].name
        problem(
            f"its newest release, {newest}, is ahead of Cargo.toml's {current}: "
            f"`packaging/release.py {newest}` sets the version",
            CHANGELOG,
        )
    if log.found_links != log.links(files.repository):
        problem("the links at its end aren't those of its headings: run `packaging/release.py --sync`", CHANGELOG)
    if listed_releases(files.text[METAINFO]) != dated_releases(log):
        problem("its releases aren't the changelog's: run `packaging/release.py --sync`", METAINFO)

    if release:
        unreleased = log.section(UNRELEASED)
        waiting = unreleased is not None and unreleased.has_notes()
        section = log.section(current)
        if section is None or not section.has_notes():
            problem(
                f"it has no notes for {current}, the version in Cargo.toml: "
                f"`packaging/release.py {current}` makes the unreleased notes its section",
                CHANGELOG,
            )
        elif waiting:
            problem(
                f"the notes under [{UNRELEASED}] would be in no release: run `packaging/release.py patch` "
                f"(or `packaging/release.py {current}`, if {current} isn't out yet)",
                CHANGELOG,
            )
    return problems


def status(root, released=released_on_origin, say=print):
    """Says where things stand and what to run next."""
    files = Files(root)
    log = files.log
    current = show(files.version)
    out = released(files.root, current)
    state = {True: "released", False: "not released yet", None: "git can't say whether it is out"}[out]
    say(f"Cargo.toml     {current} ({state})")
    releases = log.releases()
    say(f"CHANGELOG.md   {releases[0].heading()[3:] if releases else 'no release yet'}")
    unreleased = log.section(UNRELEASED)
    waiting = unreleased is not None and unreleased.has_notes()
    say(f"Unreleased     {'notes waiting for a release' if waiting else 'no notes'}")
    section = log.section(current)
    if out is None:
        say("\nPreparing a release needs to know that: try again with a connection to origin.")
    elif out and waiting:
        say("\n`packaging/release.py patch` (or minor, major, or a version) prepares the next release.")
    elif waiting:
        say(f"\n`packaging/release.py {current}` makes the unreleased notes part of {current}.")
    elif not out and section is not None and section.has_notes():
        say(f"\n{current} is prepared: commit, and open the pull request into main.")
    else:
        say(f"\nNothing to release: notes go under `## [{UNRELEASED}]` at the top of {CHANGELOG}.")


def main(arguments=None):
    parser = argparse.ArgumentParser(
        description="Prepares a release: the version, the changelog and the release list.",
        epilog="Without arguments it shows where things stand. See docs/releasing.md.",
    )
    parser.add_argument("version", nargs="?", help="X.Y.Z, or patch, minor or major from Cargo.toml's")
    parser.add_argument("--check", action="store_true", help="check the files; change nothing")
    parser.add_argument("--release", action="store_true", help="with --check: ready to release, too")
    parser.add_argument("--sync", action="store_true", help="write the links and the release list again")
    parser.add_argument("--date", help="the release's date, YYYY-MM-DD (default: today)")
    parser.add_argument("--root", default=Path(__file__).resolve().parent.parent, help=argparse.SUPPRESS)
    options = parser.parse_args(arguments)
    if sum((bool(options.version), options.check, options.sync)) > 1:
        parser.error("a version, --check and --sync don't go together")
    if options.release and not options.check:
        parser.error("--release goes with --check")
    if options.date and not DATE.match(options.date):
        parser.error("--date reads YYYY-MM-DD")

    annotate = os.environ.get("GITHUB_ACTIONS") == "true"

    def report(problem):
        where = f"{problem.file}: " if problem.file else ""
        if annotate:
            print(f"::error{' file=' + problem.file if problem.file else ''}::{where}{problem}")
        else:
            print(f"error: {where}{problem}", file=sys.stderr)

    try:
        if options.check:
            problems = check(options.root, options.release)
            for problem in problems:
                report(problem)
            if not problems:
                files = Files(options.root)
                ready = ", ready to release" if options.release else ""
                print(f"Version and changelog agree: {show(files.version)}{ready}.")
            return 1 if problems else 0
        if options.sync:
            written = sync(options.root)
            print("Written again: " + ", ".join(written) if written else "Nothing to change.")
            return 0
        if not options.version:
            status(options.root)
            return 0
        today = options.date or datetime.date.today().isoformat()
        name, written = prepare(options.root, options.version, today)
        if written:
            print(f"Devixar {name}, {today}. Changed: " + ", ".join(written) + ".")
            print("Nothing is committed. Next: look at the diff, commit, and open the pull request into main.")
        else:
            print(f"Devixar {name} is prepared already: nothing to change.")
        return 0
    except Problem as problem:
        report(problem)
        return 1


if __name__ == "__main__":
    sys.exit(main())

import io
import json
import os
from pathlib import Path
import stat
import tarfile
from typing import TYPE_CHECKING
from urllib.parse import unquote

from hypothesis import given
from hypothesis import strategies as st

from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace
from tool.notes.adoption import Adoption
from tool.notes.bump import Bump
from tool.notes.candidate import Candidate, Reason
from tool.notes.changelog import Changelog
from tool.notes.collector import Collector
from tool.notes.crate import Crate
from tool.notes.entry import Entry
from tool.notes.github import GitHub
from tool.notes.kind import Kind
from tool.notes.line import Line
from tool.notes.locks import Locks
from tool.notes.nightly import Nightly
from tool.notes.npm import Npm
from tool.notes.pypi import Pypi
from tool.notes.release import Release
from tool.notes.report import Report
from tool.notes.scope import Scope
from tool.notes.version import Version
from tool.notes.web import Web

if TYPE_CHECKING:
    from tool.notes.source import Source


class Fixtures(Web):
    """The web as the sources read it, answered from staged pages: nothing leaves the test."""

    def __init__(self, pages: dict[str, object] | None = None) -> None:
        super().__init__(Shell(Path.cwd()))
        self.signed = False
        self.pages = pages or {}
        self.asked: list[str] = []

    def fetch(self, url: str, accept: str = "*/*") -> bytes | None:
        del accept
        self.asked.append(url)
        found = self.pages.get(url)
        if isinstance(found, bytes):
            return found
        if isinstance(found, str):
            return found.encode()
        return None if found is None else json.dumps(found).encode()

    def github(self, path: str) -> object:
        self.asked.append(path)
        return self.pages.get(unquote(path))


def tarball(top: str, files: dict[str, str]) -> bytes:
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz") as tar:
        for name, text in files.items():
            body = text.encode()
            info = tarfile.TarInfo(f"{top}/{name}")
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    return data.getvalue()


def release(tag: str, body: str) -> dict[str, object]:
    return {"tag_name": tag, "html_url": f"https://github.com/o/r/releases/tag/{tag}", "body": body}


KEEP = """# Changelog

## [Unreleased]

- Not yet.

## [2.1.0] - 2026-09-01

### Added

- A `Client.reconnect()` method that resumes
  a dropped session.

### Fixed

- Fixed a leak in `close`.

## [2.0.0] - 2026-08-01

### Removed

- The `legacy` option.

## [1.9.0] - 2026-07-01

### Added

- Too old to list.
"""


def test_a_body_sorts_into_breaking_features_and_fixes_by_heading_or_prefix() -> None:
    body = """## What's Changed
- feat(api): add `stream()` by @someone in https://github.com/o/r/pull/12
- fix: retry on reset (#13)
- feat!: drop Node 18
- chore: bump deps
- **reporter**:
  - Fix the summary line
### Bug Fixes
- the parser no longer
  hangs on `\\r`
"""
    parsed = Release.parse("1.0.0", "link", body)
    assert [line.text for line in parsed.features] == ["add `stream()`"]
    assert [line.link for line in parsed.features] == ["https://github.com/o/r/pull/12"]
    assert [line.text for line in parsed.fixes] == [
        "retry on reset (#13)",
        "Fix the summary line",
        "the parser no longer hangs on `\\r`",
    ]
    assert [line.text for line in parsed.breaking] == ["drop Node 18"]


def test_a_setext_changelog_reads_like_an_atx_one() -> None:
    text = "Version 1.98.0 (2026-08-20)\n===========\n\nLanguage\n--------\n- Stabilize `x`.\n"
    (section,) = Release.atx(text)[:1]
    assert section == "# Version 1.98.0 (2026-08-20)"
    assert Release.parse("1.98.0", "", text).features == (Line("Stabilize `x`.", "", "1.98.0"),)


@given(
    st.tuples(st.integers(0, 9), st.integers(0, 9), st.integers(0, 9)),
    st.sampled_from(["", "-rc.1", "-beta.2", "-alpha"]),
)
def test_a_prerelease_sorts_before_its_release_and_only_a_prerelease_target_brings_one(
    numbers: tuple[int, int, int],
    label: str,
) -> None:
    text = ".".join(map(str, numbers))
    final = Version.decode(text)
    pre = Version.decode(text + label)
    assert final is not None
    assert pre is not None
    assert pre.text == text + label
    if label:
        assert pre < final
        older = Version.decode("0.0.0-alpha")
        assert older is not None
        assert not pre.within(older, final) or pre == older
        assert pre.within(older, pre) or pre <= older


def test_a_tag_belongs_to_the_package_it_names_or_to_the_repository_bare() -> None:
    assert GitHub.owns("v1.2.3", "vitest")
    assert GitHub.owns("@vitest/browser@5.0.0", "@vitest/browser")
    assert GitHub.owns("version_132", "binaryen")
    assert not GitHub.owns("@vitest/ui@5.0.0", "@vitest/browser")
    assert GitHub.owns("serde_json-v1.0.1", "serde_json")
    assert GitHub.slug({"url": "git+https://github.com/websockets/ws.git"}) == "websockets/ws"
    assert GitHub.slug("github:o/r") == "o/r"
    assert GitHub.slug("https://gitlab.com/o/r") is None


def test_npm_reads_github_releases_between_the_two_versions() -> None:
    web = Fixtures({
        "https://registry.npmjs.org/ws/8.22.0": {"repository": {"url": "git+https://github.com/websockets/ws.git"}},
        "repos/websockets/ws/releases?per_page=100&page=1": [
            release("8.22.0", "# Features\n\n- Introduced the `protocols` option.\n"),
            release("8.21.0-beta.1", "# Features\n\n- A prerelease, left out.\n"),
            release("8.21.0", "# Bug fixes\n\n- Fixed a crash.\n"),
            release("8.20.0", "# Features\n\n- Already held.\n"),
        ],
    })  # fmt: skip
    entry = Npm(web).entry(Bump(Scope.PACKAGE, "ws", Kind.NPM, "8.20.0", "8.22.0"))
    assert entry.source == "GitHub releases"
    assert [r.version for r in entry.releases] == ["8.22.0", "8.21.0"]
    assert [line.text for line in entry.features] == ["Introduced the `protocols` option."]
    assert [(line.text, line.version) for line in entry.fixes] == [("Fixed a crash.", "8.21.0")]
    assert "https://github.com/websockets/ws" in entry.links


def test_npm_falls_back_to_the_changelog_its_tarball_ships() -> None:
    url = "https://registry.npmjs.org/-/lib-2.1.0.tgz"
    web = Fixtures({
        "https://registry.npmjs.org/@scope%2Flib/2.1.0": {"dist": {"tarball": url}},
        url: tarball("package", {"CHANGELOG.md": KEEP, "src/CHANGELOG.md": "# 9.9.9\n- no\n"}),
    })  # fmt: skip
    entry = Npm(web).entry(Bump(Scope.PACKAGE, "@scope/lib", Kind.NPM, "1.9.0", "2.1.0"))
    assert entry.source == "CHANGELOG.md"
    assert [r.version for r in entry.releases] == ["2.1.0", "2.0.0"]
    assert [line.text for line in entry.breaking] == ["The `legacy` option."]
    assert [line.text for line in entry.features] == [
        "A `Client.reconnect()` method that resumes a dropped session.",
    ]


LIB = "https://github.com/o/lib"


def test_a_crate_reads_its_registry_source_changelog_before_github(tmp_path: Path) -> None:
    source = tmp_path / "registry/src/index.crates.io-1/lib-2.1.0"
    source.mkdir(parents=True)
    (source / "CHANGELOG.md").write_text(KEEP)
    web = Fixtures(
        {
            "https://crates.io/api/v1/crates/lib": {
                "crate": {"repository": "https://github.com/o/lib"},
            },
        },
    )
    entry = Crate(web, tmp_path).entry(Bump(Scope.RUST, "lib", Kind.CRATE, "1.9.0", "2.1.0"))
    assert entry.source == "CHANGELOG.md"
    assert [line.text for line in entry.fixes] == ["Fixed a leak in `close`."]
    assert not [asked for asked in web.asked if asked.startswith("repos/")]


def test_a_crate_without_a_changelog_reads_its_github_releases(tmp_path: Path) -> None:
    web = Fixtures({
        "https://crates.io/api/v1/crates/lib": {"crate": {"repository": LIB}},
        f"{Crate.STATIC}lib/lib-2.1.0.crate": tarball("lib-2.1.0", {"README.md": "x"}),
        "repos/o/lib/releases?per_page=100&page=1": [
            release("lib-v2.1.0", "## Fixed\n- A fix.\n"),
            release("other-v2.1.0", "## Fixed\n- Not ours.\n"),
            release("lib-v2.0.0", ""),
        ],
    })  # fmt: skip
    entry = Crate(web, tmp_path).entry(Bump(Scope.RUST, "lib", Kind.CRATE, "2.0.0", "2.1.0"))
    assert entry.source == "GitHub releases"
    assert [line.text for line in entry.fixes] == ["A fix."]


def test_pypi_reads_the_github_releases_its_project_urls_name() -> None:
    web = Fixtures({
        "https://pypi.org/pypi/rich/json": {
            "info": {"project_urls": {"Documentation": "https://rich.readthedocs.io", "Source": "https://github.com/Textualize/rich"}},
        },
        "repos/Textualize/rich/releases?per_page=100&page=1": [
            release("v15.0.0", "## Changed\n- BREAKING: drop Python 3.8\n## Added\n- Add `Live`"),
            release("v14.0.0", ""),
        ],
    })  # fmt: skip
    entry = Pypi(web).entry(Bump(Scope.TOOLS, "rich", Kind.PYPI, "14.0.0", "15.0.0"))
    assert entry.source == "GitHub releases"
    assert [line.text for line in entry.breaking] == ["BREAKING: drop Python 3.8"]
    assert [line.text for line in entry.features] == ["Add `Live`"]


def test_the_nightly_reads_stable_notes_between_its_dates_and_labelled_merges() -> None:
    notes = (
        "Version 1.99.0 (2026-10-01)\n=========\n\nLanguage\n--------\n- Later.\n\n"
        "Version 1.98.0 (2026-08-20)\n==========================\n\n"
        "Compatibility Notes\n-------------------\n- A lint is denied by default.\n\n"
        "Version 1.97.0 (2026-07-09)\n==========================\n\nLanguage\n--------\n- Older.\n"
    )
    bump = Bump(Scope.RUST, "nightly", Kind.NIGHTLY, "2026-07-09", "2026-09-30")
    query = f"search/issues?q=repo:rust-lang/rust is:pr is:merged merged:{bump.old}..{bump.new}"
    pr = "https://github.com/rust-lang/rust/pull/"
    web = Fixtures({
        Nightly.NOTES: notes,
        f"{query} label:A-rustdoc-json&per_page=50&sort=created&order=asc": {
            "items": [
                {"title": "Rollup of 8 pull requests", "html_url": f"{pr}1"},
                {"title": "rustdoc-json: add item paths", "html_url": f"{pr}2"},
            ],
        },
        f"{query} label:relnotes&per_page=50&sort=created&order=asc": {
            "items": [{"title": "Stabilize `Allocator`", "html_url": f"{pr}3"}],
        },
    })  # fmt: skip
    entry = Nightly(web).entry(bump)
    assert [r.version for r in entry.releases] == ["nightly-2026-09-30", "1.98.0"]
    assert [line.link for line in entry.breaking] == [f"{pr}2", ""]
    assert entry.breaking[1].text == "A lint is denied by default."
    assert [line.text for line in entry.features] == ["Stabilize `Allocator` (relnotes)"]


class Counting:
    """A source that counts what it was asked, answering one release for each."""

    def __init__(self) -> None:
        self.asked: list[Bump] = []

    def entry(self, bump: Bump) -> Entry:
        self.asked.append(bump)
        found = Release.parse(bump.new, "", "- fix: one")
        return Entry(bump, "fixture" if bump.name != "silent" else "", (), (found,))


def test_a_found_entry_is_cached_and_a_missing_one_asked_again(tmp_path: Path) -> None:
    counting = Counting()
    sources: dict[Kind, Source] = {Kind.NPM: counting}
    bumps = (
        Bump(Scope.PACKAGE, "loud", Kind.NPM, "1.0.0", "1.1.0"),
        Bump(Scope.PACKAGE, "silent", Kind.NPM, "1.0.0", "1.1.0"),
        Bump(Scope.PACKAGE, "@scoped/name", Kind.NPM, "1.0.0", "1.1.0"),
    )
    first = Collector(tmp_path, sources).collect(bumps)
    second = Collector(tmp_path, sources).collect(bumps)
    assert first == second
    assert sorted(bump.name for bump in counting.asked) == [
        "@scoped/name", "loud", "silent", "silent",
    ]  # fmt: skip
    assert [entry.bump.name for entry in first] == ["@scoped/name", "loud", "silent"]


CARGO = """[workspace.dependencies]
serde = "1"
rand09 = { version = "0.9", package = "rand" }
local = { path = "crates/local" }
"""


def lock(serde: str, rand: str) -> str:
    rows = [("serde", serde), ("rand", "0.8.5"), ("rand", rand), ("local", "0.0.0"), ("syn", serde)]
    return "".join(
        f'[[package]]\nname = "{name}"\nversion = "{version}"\n'
        + (
            ""
            if name == "local"
            else 'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
        )
        + "\n"
        for name, version in rows
    )


def pnpm(ws: str, react: str) -> str:
    return f"""lockfileVersion: '9.0'

importers:

  .:
    devDependencies:
      ws:
        specifier: 'catalog:'
        version: {ws}
      vite:
        specifier: npm:@voidzero-dev/vite-plus-core@^1.0.0
        version: '@voidzero-dev/vite-plus-core@1.0.0(@types/node@26.6.3)'
      app:
        specifier: workspace:*
        version: link:packages/app

  demos/expo:
    dependencies:
      react:
        specifier: 'catalog:'
        version: {react}(react-dom@1.0.0)
      ws:
        specifier: 'catalog:'
        version: {ws}

packages:

  ws@{ws}:
    resolution: {{}}
"""


UV = """[[package]]
name = "rich"
version = "{rich}"

[[package]]
name = "tool"
version = "0.0.0"
dependencies = [{{ name = "rich" }}]

[package.dev-dependencies]
dev = [{{ name = "ruff" }}]

[[package]]
name = "ruff"
version = "0.16.9"
"""


def files(*versions: str) -> dict[str, str]:
    """Return the pinning files at `serde`, `rand`, `ws`, `react`, `rich` and the nightly's date."""
    serde, rand, ws, react, rich, date = versions
    return {
        "Cargo.toml": CARGO,
        "Cargo.lock": lock(serde, rand),
        "pnpm-lock.yaml": pnpm(ws, react),
        "uv.lock": UV.format(rich=rich),
        "rust-toolchain.toml": f'[toolchain]\nchannel = "nightly-{date}"\n',
    }


def test_the_moves_are_the_direct_dependencies_each_scope_owns() -> None:
    before = files("1.0.1", "0.9.0", "8.21.0", "19.1.0", "14.0.0", "2026-09-01")
    after = files("1.0.2", "0.9.1", "8.22.0", "19.2.0", "15.0.0", "2026-09-30")
    moves = Locks.read(before.get).moves(Locks.read(after.get))
    assert [(b.scope.value, b.kind.value, b.name, b.old, b.new) for b in moves] == [
        ("rust", "nightly", "nightly", "2026-09-01", "2026-09-30"),
        ("rust", "crate", "rand", "0.9.0", "0.9.1"),
        ("rust", "crate", "serde", "1.0.1", "1.0.2"),
        ("package", "npm", "ws", "8.21.0", "8.22.0"),
        ("demos", "npm", "react", "19.1.0", "19.2.0"),
        ("tools", "pypi", "rich", "14.0.0", "15.0.0"),
    ]
    assert Locks.read(before.get).pins[Kind.NPM, "@voidzero-dev/vite-plus-core"][1] == "1.0.0"
    assert Locks.read({}.get).moves(Locks.read(after.get)) == ()


def note(name: str, scope: Scope, text: str) -> Entry:
    found = Release.parse("2.0.0", "https://example.com/r", text)
    bump = Bump(scope, name, Kind.NPM, "1.0.0", "2.0.0")
    return Entry(bump, "fixture", (f"https://github.com/o/{name.rsplit('/', 1)[-1]}",), (found,))


def test_adoption_finds_our_identifiers_workarounds_and_every_hold(tmp_path: Path) -> None:
    (tmp_path / "packages/app").mkdir(parents=True)
    (tmp_path / "packages/app/a.ts").write_text(
        "const client = new Client();\nclient.reconnect();\n"
        "// TODO: drop this retry once ws fixes https://github.com/o/ws/issues/9\n"
        "// wait until the queue drains\n",
    )
    (tmp_path / "pnpm-workspace.yaml").write_text(
        'overrides:\n  vite: "catalog:"\n  # Turso\'s build is linked against emnapi 1.8.1.\n'
        '  "a>@emnapi/core": 1.8.1\n  "a>@emnapi/runtime": 1.8.1\n'
        "patchedDependencies:\n  convex-test@0.0.60: patches/convex-test@0.0.60.patch\n",
    )
    entries = (
        note(
            "ws",
            Scope.PACKAGE,
            "### Added\n- `Client.reconnect()` resumes.\n- A `build` step.\n",
        ),
        note("@tursodatabase/database-wasm", Scope.PACKAGE, ""),
    )
    found = Adoption(tmp_path, Shell(tmp_path)).candidates(entries)
    by = {reason: [c for c in found if c.reason is reason] for reason in Reason}
    assert [(c.names, c.places) for c in by[Reason.FEATURE]] == [
        (("ws",), ("packages/app/a.ts:2",)),
    ]
    assert [(c.names, c.places) for c in by[Reason.WORKAROUND]] == [
        (("ws",), ("packages/app/a.ts:3",)),
    ]
    held = {c.places[0]: c.names for c in by[Reason.HELD]}
    assert held == {
        "pnpm-workspace.yaml:4": ("@tursodatabase/database-wasm",),
        "pnpm-workspace.yaml:5": ("@tursodatabase/database-wasm",),
        "pnpm-workspace.yaml:7": (),
    }


FAKE_JJ = """#!/bin/sh
case "$1 $2" in
  "log --no-graph") echo "abc123 deps: move dependencies to their latest releases" ;;
  "file show") cat "$ROOT/before/$6" 2>/dev/null || exit 1 ;;
esac
"""


def test_changelog_reports_from_before_the_last_update_commit(tmp_path: Path) -> None:
    before = files("1.0.1", "0.9.0", "8.21.0", "19.1.0", "14.0.0", "2026-09-01")
    after = files("1.0.1", "0.9.0", "8.22.0", "19.1.0", "14.0.0", "2026-09-01")
    for name, text in before.items():
        (tmp_path / "before" / name).parent.mkdir(exist_ok=True)
        (tmp_path / "before" / name).write_text(text)
        (tmp_path / name).write_text(after[name])
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin/jj").write_text(FAKE_JJ)
    (tmp_path / "bin/jj").chmod(stat.S_IRWXU)
    env = {**os.environ, "ROOT": str(tmp_path), "PATH": f"{tmp_path / 'bin'}:{os.environ['PATH']}"}
    changelog = Changelog(Workspace(tmp_path), Shell(tmp_path, env=env), Output())
    changelog.web = Fixtures()
    report = changelog.since()
    assert [entry.bump.name for entry in report.entries] == ["ws"]
    assert report.against.startswith("before abc123 (deps: move")
    written = tmp_path / "target/tool/update"
    assert (written / "changelog.md").read_text() == report.markdown()
    assert json.loads((written / "changelog.json").read_text()) == report.encode()


NAMES = st.text("abcdefgh-", min_size=1, max_size=6).map(lambda name: f"p{name}")
VERSIONS = st.sampled_from(["1.0.0", "1.2.0", "2.0.0-rc.1", "2.0.0"])
TEXTS = st.text("abc `xyz`:", min_size=3, max_size=12)


@st.composite
def entries(draw: st.DrawFn) -> list[Entry]:
    names = draw(st.lists(NAMES, min_size=1, max_size=8, unique=True))
    found = []
    for name in names:
        lines = draw(
            st.lists(
                st.tuples(st.sampled_from(["- feat: ", "- fix: ", "- feat!: "]), TEXTS),
                max_size=12,
            ),
        )
        body = "\n".join(prefix + text for prefix, text in lines)
        releases = tuple(
            Release.parse(version, f"https://x/{version}", body)
            for version in draw(st.lists(VERSIONS, max_size=2, unique=True))
        )
        bump = Bump(draw(st.sampled_from(list(Scope))), name, Kind.NPM, "0.1.0", "2.0.0")
        found.append(Entry(bump, "fixture" if releases else "", (f"https://x/{name}",), releases))
    return found


CANDIDATES = st.lists(
    st.builds(
        Candidate,
        st.sampled_from(list(Reason)),
        st.lists(NAMES, max_size=2).map(tuple),
        TEXTS,
        st.just(""),
        st.lists(st.sampled_from(["a.ts:1", "b.rs:2"]), max_size=2).map(tuple),
    ),
    max_size=6,
)


@given(st.data(), entries(), CANDIDATES)
def test_the_report_groups_and_orders_its_entries_the_same_whatever_the_order_given(
    data: st.DataObject,
    found: list[Entry],
    candidates: list[Candidate],
) -> None:
    shuffled = data.draw(st.permutations(found))
    others = data.draw(st.permutations(candidates))
    one = Report("x", tuple(found), tuple(candidates))
    two = Report("x", tuple(shuffled), tuple(others))
    assert one.markdown() == two.markdown()
    assert one.encode() == two.encode()
    lines = one.markdown().split("\n")
    scopes = [line[3:] for line in lines if line.startswith("## ") and line[3:] in set(Scope)]
    assert scopes == [scope.value for scope in Scope if any(e.bump.scope is scope for e in found)]
    for scope in Scope:
        listed = [entry["name"] for entry in one.encode()["scopes"][scope.value]]
        assert listed == sorted(listed, key=str.casefold)
    for entry in found:
        bullets = [line for line in one.entry(entry) if line.startswith("- ")]
        shown = sum(
            min(len(part), Entry.SHOWN) + (len(part) > Entry.SHOWN) for _, part in entry.parts
        )
        assert len(bullets) == shown

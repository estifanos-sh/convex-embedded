from dataclasses import replace
from datetime import UTC, datetime, timedelta
from functools import cached_property
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, Annotated, Any, ClassVar

import typer

from tool.commands.generate import Generate
from tool.commands.setup import Browser, Setup
from tool.core.command import Command
from tool.core.error import FailureError, RefusalError
from tool.notes.changelog import Changelog
from tool.notes.scope import Scope
from tool.pnpm.patch import Patch
from tool.pnpm.settings import Settings
from tool.pnpm.spec import Spec
from tool.release.manifest import Manifest

if TYPE_CHECKING:
    from tool.notes.locks import Locks


class Update(Command):
    """Move every dependency to its latest release, from the one place each is versioned.

    Nothing is held: what an upgrade breaks surfaces in the validate that follows. Each scope
    moves only what it owns, then runs what depends on it:

    - `rust`: cargo dependencies, `Cargo.lock` and the dated nightly (with rust-lld's libLLVM
      link), then the contracts;
    - `package`: every catalog entry a non-demo workspace declares (one the demos share too),
      those manifests' own ranges, their patches, and each `@vitest/*` at exactly the version
      vite-plus pins, so the lock never holds two; Playwright's browsers when it moved; then the
      contracts;
    - `demos`: the ranges only the demos declare and the Expo SDK set (`expo` and every package
      its `bundledNativeModules.json` names), which `expo install --fix` then aligns;
    - `tools`: the uv lock.

    JavaScript ranges are rewritten where they are declared, the catalog or a manifest, from
    `pnpm outdated`: `pnpm update --latest` fights the catalog, adding each package to it again
    and writing ranges over `catalog:` in manifests. Each pnpm patch is then keyed by the version
    its package resolves to, and rebased onto it when that moved.

    Every run ends by collecting the release notes of each direct dependency it moved, old to
    new, into `target/tool/update/changelog.md` (and `changelog.json`), with the places in our
    source a new feature, a fixed bug or a held override may simplify (`tool/notes/`).
    `--changelog` writes that report again, moving nothing, for what moved since before the
    latest commit titled `deps: move …`, which opens an update's stack.

    The nightly stays a dated channel because the contract IDs digest rustdoc JSON, whose shape
    moves between nightlies; every machine on one date derives the same IDs.
    """

    name = "update"
    summary = "Move every dependency to its latest release."
    panel = "Set up"
    examples = (
        ("tool update", "every scope"),
        ("tool update rust", "cargo, the nightly, contracts"),
        ("tool update package demos", "the JavaScript side"),
        ("tool update --changelog", "the last update's release notes, moving nothing"),
    )

    SECTIONS: ClassVar[tuple[str, ...]] = (
        "dependencies",
        "devDependencies",
        "optionalDependencies",
    )
    PATCHES: ClassVar[str] = "patchedDependencies"
    CATALOG: ClassVar[str] = "catalog:"
    DEMOS: ClassVar[str] = "demos"
    EXPO: ClassVar[str] = "demos/expo"
    PINNER: ClassVar[str] = "vite-plus"
    # pnpm skips an install whose manifests and lockfile look unchanged, and a patch entry put
    # back after being set aside does not count as a change, so it would stay unapplied.
    INSTALL: ClassVar[tuple[str, ...]] = ("install", "--config.optimistic-repeat-install=false")

    @Command.line
    def run(
        self,
        scopes: Annotated[
            list[Scope] | None,
            typer.Argument(
                metavar="SCOPE...",
                help=(
                    "What to move; every scope when none is named. rust: cargo, Cargo.lock and "
                    "the nightly. package: the catalog entries the package declares (shared ones "
                    "too), its manifests, patches, vitest pins and Playwright. demos: the demos' "
                    "own ranges and the Expo SDK. tools: the uv lock."
                ),
                show_default=False,
            ),
        ] = None,
        *,
        changelog: Annotated[
            bool,
            typer.Option(
                "--changelog",
                help=(
                    "Move nothing: write the release notes of what moved since before the latest "
                    "commit titled `deps: move`."
                ),
            ),
        ] = False,
    ) -> None:
        notes = Changelog(self.workspace, self.shell, self.output)
        if changelog:
            notes.since()
            return
        before = notes.locks()
        chosen = frozenset(scopes or Scope)
        if chosen & {Scope.PACKAGE, Scope.DEMOS}:
            self.javascript(chosen)
        if Scope.RUST in chosen:
            self.rust()
        if Scope.TOOLS in chosen:
            self.shell.run("uv", "lock", "--upgrade")
        if chosen & {Scope.RUST, Scope.PACKAGE}:
            self.generate()
        self.notes(notes, before)
        self.output.result("next: uv run tool validate")

    def notes(self, changelog: Changelog, before: Locks) -> None:
        changelog.write(before.moves(changelog.locks()), "the update just run")

    def rust(self) -> None:
        self.shell.run("cargo", "upgrade", "--incompatible", "allow")
        self.shell.run("cargo", "update")
        self.nightly()

    def generate(self) -> None:
        Generate(self.workspace, self.shell, self.output).run()

    def javascript(self, scopes: frozenset[Scope]) -> None:
        """Move the scopes' ranges, refresh the lockfile, align Expo, and carry every patch."""
        report = self.outdated()
        latest = {name: entry["latest"] for name, entry in report.items()}
        pins = self.pins(latest) if Scope.PACKAGE in scopes else {}
        playwright = self.locked("playwright")
        self.catalog(report, latest, pins, scopes)
        self.manifests(report, latest, pins, scopes)
        settings = Settings.open(self.workspace.root)
        patches = settings.patches
        for key in patches:
            settings.remove(self.PATCHES, key)
        settings.write()
        try:
            self.shell.run("pnpm", *self.INSTALL)
            self.shell.run("pnpm", "update", "--recursive", "--no-save", *self.filters(scopes))
            if Scope.DEMOS in scopes:
                self.expo()
        except BaseException:
            self.restore(patches)
            raise
        for key, path in patches.items():
            self.repatch(key, path)
        self.shell.run("pnpm", *self.INSTALL)
        if Scope.PACKAGE in scopes and self.locked("playwright") != playwright:
            browsers = [Browser.CHROMIUM, Browser.WEBKIT]
            Setup(self.workspace, self.shell, self.output).run(browsers=browsers)

    def filters(self, scopes: frozenset[Scope]) -> tuple[str, ...]:
        """Return the `pnpm update` filter that keeps the refresh inside the chosen scopes."""
        if {Scope.PACKAGE, Scope.DEMOS} <= scopes:
            return ()
        demos = f"./{self.DEMOS}/**"
        return ("--filter", demos if Scope.DEMOS in scopes else f"!{demos}")

    def outdated(self) -> dict[str, dict[str, Any]]:
        """Return `pnpm outdated`'s report: each outdated direct dependency and who declares it."""
        with self.output.task("pnpm outdated") as task:
            found = self.shell.capture("pnpm", "outdated", "--recursive", "--format", "json")
            # It exits 1 when anything is outdated, so only output that is not JSON failed.
            try:
                report = json.loads(found.stdout or "{}")
            except json.JSONDecodeError:
                report = None
            if not isinstance(report, dict):
                raise FailureError(
                    what="`pnpm outdated`",
                    code=found.returncode,
                    detail=found.stderr.strip(),
                )
            task.update(f"{len(report)} outdated")
        return {
            name: entry
            for name, entry in report.items()
            if isinstance(entry, dict) and isinstance(entry.get("latest"), str)
        }

    def pins(self, latest: dict[str, str]) -> dict[str, str]:
        """Return the exact vitest versions the vite-plus the update lands on pins."""
        declared = next(
            (
                spec
                for name, value in Settings.open(self.workspace.root).catalog.items()
                if (spec := Spec.decode(value)) is not None and spec.installs(name) == self.PINNER
            ),
            None,
        )
        version = latest.get(self.PINNER) or (declared and declared.version)
        if not version:
            return {}
        fields = ("dependencies", "optionalDependencies", "peerDependencies")
        found = json.loads(
            self.shell.read("pnpm", "view", f"{self.PINNER}@{version}", *fields, "--json") or "{}",
        )
        tables = [found.get(field) or {} for field in fields] if fields[0] in found else [found]
        return {
            name: pin
            for table in tables
            for name, pin in table.items()
            if (name == "vitest" or name.startswith("@vitest/"))
            and (spec := Spec.decode(pin)) is not None
            and not spec.prefix
        }

    @cached_property
    def sdk(self) -> frozenset[str]:
        """Return the Expo SDK set: `expo` and every package its installed SDK fixes."""
        table = self.workspace.root / self.EXPO / "node_modules/expo/bundledNativeModules.json"
        named = json.loads(table.read_text()) if table.exists() else {}
        return frozenset({"expo", *named})

    def owner(self, name: str, where: set[Path], pins: dict[str, str]) -> Scope:
        """Return the scope that moves `name`, declared by the workspaces at `where`."""
        if name in pins:
            return Scope.PACKAGE
        if name in self.sdk:
            return Scope.DEMOS
        demos = self.workspace.root / self.DEMOS
        if where and all(place.is_relative_to(demos) for place in where):
            return Scope.DEMOS
        return Scope.PACKAGE

    def moved(self, name: str, value: str, latest: dict[str, str], pins: dict[str, str]) -> str:
        """Return `value` moved to its package's pin or latest release; `value` if neither."""
        spec = Spec.decode(value)
        if spec is None:
            return value
        installs = spec.installs(name)
        if installs in pins:
            return replace(spec, prefix="").moved(pins[installs])
        version = latest.get(installs)
        return value if version is None else spec.moved(version)

    @staticmethod
    def dependents(entry: dict[str, Any] | None) -> set[Path]:
        return {
            Path(dependent["location"])
            for dependent in (entry or {}).get("dependentPackages") or ()
            if isinstance(dependent, dict) and isinstance(dependent.get("location"), str)
        }

    def catalog(
        self,
        report: dict[str, dict[str, Any]],
        latest: dict[str, str],
        pins: dict[str, str],
        scopes: frozenset[Scope],
    ) -> None:
        settings = Settings.open(self.workspace.root)
        for name, value in settings.catalog.items():
            spec = Spec.decode(value)
            installs = name if spec is None else spec.installs(name)
            where = self.dependents(report.get(installs))
            if self.owner(installs, where, pins) not in scopes:
                continue
            moved = self.moved(name, value, latest, pins)
            if moved != value:
                settings.assign("catalog", name, moved)
                self.output.item(("~ ", "accent"), name, f"{value} → {moved}")
        settings.write()

    def manifests(
        self,
        report: dict[str, dict[str, Any]],
        latest: dict[str, str],
        pins: dict[str, str],
        scopes: frozenset[Scope],
    ) -> None:
        """Move the ranges a workspace manifest declares itself, outside the catalog."""
        root = self.workspace.root
        locations = set().union(*(self.dependents(entry) for entry in report.values()))
        for location in sorted(locations):
            path = location / "package.json"
            manifest = Manifest.open(path)
            changed = False
            for section in self.SECTIONS:
                ranges = manifest.data.get(section) or {}
                for name, value in ranges.items():
                    if self.owner(name, {location}, pins) not in scopes:
                        continue
                    moved = self.moved(name, value, latest, pins)
                    if moved != value:
                        ranges[name] = moved
                        changed = True
                        where = location.relative_to(root)
                        self.output.item(("~ ", "accent"), name, f"{value} → {moved}  ({where})")
            if changed:
                manifest.write(path)

    def expo(self) -> None:
        """Let Expo align its SDK set, then hand every range it wrote back to the catalog."""
        demo = self.workspace.root / self.EXPO
        self.shell.run("pnpm", "exec", "expo", "install", "--fix", cwd=demo)
        manifest = Manifest.open(demo / "package.json")
        settings = Settings.open(self.workspace.root)
        catalog = settings.catalog
        changed = False
        for section in self.SECTIONS:
            ranges = manifest.data.get(section) or {}
            for name, value in ranges.items():
                if value == self.CATALOG or name not in catalog:
                    continue
                ranges[name] = self.CATALOG
                changed = True
                if catalog[name] != value:
                    settings.assign("catalog", name, value)
                    self.output.item(("~ ", "accent"), name, f"{catalog[name]} → {value}  (expo)")
        if changed:
            manifest.write(demo / "package.json")
            settings.write()

    def restore(self, patches: dict[str, str]) -> None:
        """Put back patch entries a failed step left out, so none is ever silently dropped."""
        settings = Settings.open(self.workspace.root)
        for key, path in patches.items():
            if (self.workspace.root / path).exists():
                settings.assign(self.PATCHES, key, path)
        settings.write()

    def locked(self, name: str) -> set[str]:
        """Return the versions of `name` the lockfile resolves."""
        lock = self.workspace.root / "pnpm-lock.yaml"
        if not lock.exists():
            return set()
        pattern = re.compile(rf"^  '?{re.escape(name)}@(\d[^(:'\s]*)", re.MULTILINE)
        return set(pattern.findall(lock.read_text()))

    def repatch(self, key: str, path: str) -> None:
        """Key a patch by the version its package resolves to, rebased onto it if it moved."""
        patch = Patch.decode(key, path)
        versions = set() if patch is None else self.locked(patch.name)
        if patch is None or patch.version in versions:
            self.restore({key: path})
            return
        if len(versions) != 1:
            self.restore({key: path})
            raise RefusalError(
                action=f"carry {path} to a new {patch.name}",
                reason=f"the lockfile resolves {len(versions)} versions of it, not one",
                fix=f"key the patch by one exact version of {patch.name} in pnpm-workspace.yaml",
            )
        (version,) = versions
        moved = Patch(patch.name, version, f"patches/{patch.name}@{version}.patch")
        with self.workspace.temporary("patch-") as directory:
            edit = Path(directory) / "edit"
            self.shell.run("pnpm", "patch", moved.key, "--edit-dir", edit)
            applied = self.shell.capture("git", "apply", self.workspace.root / path, cwd=edit)
            if applied.returncode != 0:
                raise RefusalError(
                    action=f"move {patch.name} from {patch.version} to {version}",
                    reason=f"its patch {path} does not apply to {version}",
                    fix=(
                        f"if {version} still needs it, run `pnpm patch {moved.key}`, apply {path} "
                        f"by hand, `pnpm patch-commit` the directory and key it {moved.key}; "
                        f"if not, delete {path}. Until then {patch.name} installs unpatched"
                    ),
                )
            self.shell.run("pnpm", "patch-commit", edit, "--patches-dir", "patches")
        self.rekey(patch, moved)

    def rekey(self, patch: Patch, moved: Patch) -> None:
        """Key the entry `patch-commit` wrote by the exact version, and drop the old file."""
        root = self.workspace.root
        settings = Settings.open(root)
        for key, path in settings.patches.items():
            if key in {moved.name, moved.key}:
                settings.remove(self.PATCHES, key)
                if path != moved.path:
                    (root / path).replace(root / moved.path)
        settings.assign(self.PATCHES, moved.key, moved.path)
        settings.write()
        if patch.path != moved.path:
            (root / patch.path).unlink(missing_ok=True)
        self.output.item(("~ ", "accent"), moved.path, f"rebased from {patch.version}")

    def nightly(self) -> None:
        """Point rust-toolchain.toml at yesterday's nightly, the newest one surely published."""
        path = self.workspace.root / "rust-toolchain.toml"
        date = (datetime.now(UTC) - timedelta(days=1)).date().isoformat()
        path.write_text(
            re.sub(r'channel = "nightly-[0-9-]+"', f'channel = "nightly-{date}"', path.read_text()),
        )
        self.shell.run("rustup", "toolchain", "install")
        self.link()

    def link(self) -> None:
        """Link libLLVM where the nightly's rust-lld looks for it.

        rust-lld's rpath is `@loader_path/../lib`, `lib/rustlib/<host>/lib`, but the toolchain
        ships libLLVM in `lib`, so a wasm link fails to load it without this link.
        """
        sysroot = Path(self.shell.read("rustc", "--print", "sysroot").strip())
        host = re.search(r"^host: (\S+)$", self.shell.read("rustc", "-vV"), re.MULTILINE)
        if host is None:
            return
        rustlib = sysroot / "lib/rustlib" / host[1] / "lib"
        for library in sorted((sysroot / "lib").glob("libLLVM*")):
            link = rustlib / library.name
            if rustlib.is_dir() and not link.exists() and not link.is_symlink():
                link.symlink_to(Path("../../..") / library.name)
                self.output.item(("+ ", "accent"), str(link), "rust-lld's libLLVM")

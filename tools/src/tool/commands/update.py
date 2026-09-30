from datetime import UTC, datetime, timedelta
from fnmatch import fnmatch
import json
from pathlib import Path
import re
from typing import Any, ClassVar

from tool.core.command import Command
from tool.core.error import FailureError, RefusalError
from tool.pnpm.patch import Patch
from tool.pnpm.settings import Settings
from tool.pnpm.spec import Spec
from tool.release.manifest import Manifest


class Update(Command):
    """Move every dependency to its latest release, from the one place each is versioned.

    JavaScript ranges are rewritten where they are declared, the catalog or a manifest, from
    `pnpm outdated`: `pnpm update --latest` fights the catalog, adding each package to it again
    and writing ranges over `catalog:` in manifests. Each pnpm patch is then keyed by the version
    its package resolves to, and rebased onto it when that moved.

    The nightly stays a dated channel because the contract IDs digest rustdoc JSON, whose shape
    moves between nightlies; every machine on one date derives the same IDs.
    """

    name = "update"
    summary = "Move every dependency to its latest release."
    panel = "Set up"
    examples = (
        ("tool update", "pnpm, cargo, uv, then yesterday's nightly"),
        ("tool generate", "then regenerate, and validate"),
    )

    # Versions that do not move: Expo SDK 54 fixes the Expo and React minors, and
    # `expo install --fix` moves them with the SDK.
    HELD: ClassVar[tuple[str, ...]] = (
        "expo",
        "expo-*",
        "react",
        "react-dom",
        "@types/react",
        "react-native",
        "react-native-*",
        # vite-plus 1 with vitest 5 moves task inputs under `cache`, turns on
        # no-floating-promises, and reorders the shuffled runtime, unit and server lanes into
        # failures; held on the 0.3 and 4 lines until that migration lands.
        "vite",
        "vite-plus",
        "@voidzero-dev/*",
        "vitest",
        "@vitest/*",
        # BlockNote 0.55 reshapes the inline content and block APIs the browser demo's editor
        # binds, and static-hosting 0.2 drops `exposeUploadApi` and `getByPath` the demo backend
        # serves through; each moves with a port of that code.
        "@blocknote/*",
        "@convex-dev/static-hosting",
    )
    # napi 3 replaced the binding surface the node crate is written against (`JsObject`,
    # `CallContext`, threadsafe functions); these move once that crate is ported.
    CRATES: ClassVar[tuple[str, ...]] = ("napi", "napi-derive")
    SECTIONS: ClassVar[tuple[str, ...]] = (
        "dependencies",
        "devDependencies",
        "optionalDependencies",
    )
    PATCHES: ClassVar[str] = "patchedDependencies"
    # pnpm skips an install whose manifests and lockfile look unchanged, and a patch entry put
    # back after being set aside does not count as a change, so it would stay unapplied.
    INSTALL: ClassVar[tuple[str, ...]] = ("install", "--config.optimistic-repeat-install=false")

    @Command.line
    def run(self) -> None:
        self.javascript()
        shell = self.shell
        held = (argument for name in self.CRATES for argument in ("--exclude", name))
        shell.run("cargo", "upgrade", "--incompatible", "allow", *held)
        shell.run("cargo", "update")
        shell.run("uv", "lock", "--upgrade")
        self.nightly()
        self.output.result("next: uv run tool generate, then uv run tool validate")

    def javascript(self) -> None:
        """Move ranges to their latest releases, refresh the lockfile, and carry every patch."""
        report = self.outdated()
        latest = {name: entry["latest"] for name, entry in report.items()}
        self.catalog(latest)
        self.manifests(report, latest)
        settings = Settings.open(self.workspace.root)
        patches = settings.patches
        for key in patches:
            settings.remove(self.PATCHES, key)
        settings.write()
        try:
            self.shell.run("pnpm", *self.INSTALL)
            # A held package keeps its locked version too: vite-plus 0.3.3's declaration bundler
            # emits an export of an undeclared `__exportAll`, which the surface lane's build
            # refuses.
            held = (f"!{pattern}" for pattern in self.HELD)
            self.shell.run("pnpm", "update", "--recursive", "--no-save", *held)
        except BaseException:
            self.restore(patches)
            raise
        for key, path in patches.items():
            self.repatch(key, path)
        self.shell.run("pnpm", *self.INSTALL)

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

    def held(self, *names: str) -> bool:
        return any(fnmatch(name, pattern) for name in names for pattern in self.HELD)

    def moved(self, name: str, value: str, latest: dict[str, str]) -> str | None:
        """Return `value` moved to its package's latest release, or `None` to leave it."""
        spec = Spec.decode(value)
        if spec is None or self.held(name, spec.installs(name)):
            return None
        version = latest.get(spec.installs(name))
        if version is None or version == spec.version:
            return None
        return spec.moved(version)

    def catalog(self, latest: dict[str, str]) -> None:
        settings = Settings.open(self.workspace.root)
        for name, value in settings.catalog.items():
            moved = self.moved(name, value, latest)
            if moved is not None:
                settings.assign("catalog", name, moved)
                self.output.item(("~ ", "accent"), name, f"{value} → {moved}")
        settings.write()

    def manifests(self, report: dict[str, dict[str, Any]], latest: dict[str, str]) -> None:
        """Move the ranges a workspace manifest declares itself, outside the catalog."""
        root = self.workspace.root
        locations = {
            Path(dependent["location"])
            for entry in report.values()
            for dependent in entry.get("dependentPackages") or ()
            if isinstance(dependent, dict) and isinstance(dependent.get("location"), str)
        }
        for location in sorted(locations):
            path = location / "package.json"
            manifest = Manifest.open(path)
            changed = False
            for section in self.SECTIONS:
                ranges = manifest.data.get(section) or {}
                for name, value in ranges.items():
                    moved = self.moved(name, value, latest)
                    if moved is not None:
                        ranges[name] = moved
                        changed = True
                        where = location.relative_to(root)
                        self.output.item(("~ ", "accent"), name, f"{value} → {moved}  ({where})")
            if changed:
                manifest.write(path)

    def restore(self, patches: dict[str, str]) -> None:
        """Put back patch entries a failed step left out, so none is ever silently dropped."""
        settings = Settings.open(self.workspace.root)
        for key, path in patches.items():
            if (self.workspace.root / path).exists():
                settings.assign(self.PATCHES, key, path)
        settings.write()

    def locked(self, name: str) -> set[str]:
        """Return the versions of `name` the lockfile resolves."""
        lock = (self.workspace.root / "pnpm-lock.yaml").read_text()
        pattern = re.compile(rf"^  '?{re.escape(name)}@(\d[^(:'\s]*)", re.MULTILINE)
        return set(pattern.findall(lock))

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

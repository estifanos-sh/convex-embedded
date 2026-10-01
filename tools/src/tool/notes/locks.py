from dataclasses import dataclass
import re
import tomllib
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.notes.bump import Bump
from tool.notes.kind import Kind
from tool.notes.scope import Scope
from tool.notes.version import Version

if TYPE_CHECKING:
    from collections.abc import Callable

type Pins = dict[tuple[Kind, str], tuple[Scope, str]]


@dataclass(frozen=True, slots=True)
class Locks:
    """What an update can move, as the files that pin it read at one revision.

    Only what this repository asks for directly is read: the cargo workspace's registry
    dependencies at the version `Cargo.lock` resolves (the highest, when it holds several), each
    workspace importer's direct npm dependencies in `pnpm-lock.yaml` (a demo's alone are
    `demos`), the tools project's direct dependencies in `uv.lock`, and the dated nightly.
    Transitive moves follow from these and carry no notes of their own.
    """

    pins: Pins

    FILES: ClassVar[tuple[str, ...]] = (
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "pnpm-lock.yaml",
        "uv.lock",
    )
    NIGHTLY: ClassVar[re.Pattern[str]] = re.compile(r'channel = "nightly-([0-9-]+)"')
    IMPORTER: ClassVar[re.Pattern[str]] = re.compile(r"^  (\S[^:]*):$")
    DEPENDENCY: ClassVar[re.Pattern[str]] = re.compile(r"^      '?([^':]+)'?:$")
    VERSION: ClassVar[re.Pattern[str]] = re.compile(r"^        version: '?([^'(]+)")
    TOOLS: ClassVar[str] = "tool"

    @classmethod
    def read(cls, read: Callable[[str], str | None]) -> Self:
        """Return the pins the files `read` answers hold; a missing file holds none."""
        text = {name: read(name) or "" for name in cls.FILES}
        pins: Pins = {}
        pins.update(cls.cargo(text["Cargo.toml"], text["Cargo.lock"]))
        pins.update(cls.pnpm(text["pnpm-lock.yaml"]))
        pins.update(cls.uv(text["uv.lock"]))
        nightly = cls.NIGHTLY.search(text["rust-toolchain.toml"])
        if nightly is not None:
            pins[Kind.NIGHTLY, "nightly"] = (Scope.RUST, nightly[1])
        return cls(pins)

    def moves(self, after: Locks) -> tuple[Bump, ...]:
        """Return what moved from these pins to `after`'s, in the order the report lists it."""
        found = [
            Bump(scope, name, kind, self.pins[kind, name][1], version)
            for (kind, name), (scope, version) in after.pins.items()
            if (kind, name) in self.pins and self.pins[kind, name][1] != version
        ]
        return tuple(sorted(found, key=lambda bump: bump.sort))

    @staticmethod
    def toml(text: str) -> dict[str, Any]:
        try:
            return tomllib.loads(text)
        except tomllib.TOMLDecodeError:
            return {}

    @classmethod
    def cargo(cls, manifest: str, lock: str) -> Pins:
        declared = cls.toml(manifest).get("workspace", {}).get("dependencies", {})
        names = {
            (spec.get("package", key) if isinstance(spec, dict) else key)
            for key, spec in declared.items()
            if not (isinstance(spec, dict) and ({"path", "git"} & spec.keys()))
        }
        best: dict[str, str] = {}
        for package in cls.toml(lock).get("package", ()):
            name, version = package.get("name"), str(package.get("version", ""))
            if name not in names or not str(package.get("source", "")).startswith("registry+"):
                continue
            if name not in best or cls.newer(version, best[name]):
                best[name] = version
        return {(Kind.CRATE, name): (Scope.RUST, version) for name, version in best.items()}

    @staticmethod
    def newer(version: str, than: str) -> bool:
        one, other = Version.decode(version), Version.decode(than)
        return one is not None and (other is None or one > other)

    @classmethod
    def pnpm(cls, lock: str) -> Pins:
        pins: Pins = {}
        importer = name = None
        inside = False
        for line in lock.split("\n"):
            if line and not line.startswith(" "):
                inside = line == "importers:"
                continue
            if not inside:
                continue
            if found := cls.IMPORTER.match(line):
                importer = found[1]
            elif found := cls.DEPENDENCY.match(line):
                name = found[1]
            elif (found := cls.VERSION.match(line)) and importer is not None and name is not None:
                cls.pin(pins, importer, name, found[1])
        return pins

    @staticmethod
    def pin(pins: Pins, importer: str, name: str, version: str) -> None:
        """Pin `name` at `version`; an alias (`npm:core@1.0.0`) pins the package it installs."""
        if version.startswith(("link:", "file:", "workspace:")):
            return
        if "@" in version[1:]:
            name, version = version.rsplit("@", 1)
        scope = Scope.DEMOS if importer.startswith("demos/") else Scope.PACKAGE
        held = pins.get((Kind.NPM, name))
        if held is None or held[0] is Scope.DEMOS:
            pins[Kind.NPM, name] = (scope, version.strip())

    @classmethod
    def uv(cls, lock: str) -> Pins:
        packages = cls.toml(lock).get("package", [])
        versions = {package.get("name"): package.get("version") for package in packages}
        project = next((p for p in packages if p.get("name") == cls.TOOLS), {})
        groups = [project.get("dependencies", []), *project.get("dev-dependencies", {}).values()]
        return {
            (Kind.PYPI, name): (Scope.TOOLS, str(versions[name]))
            for group in groups
            for item in group
            if (name := item.get("name")) in versions and versions[name]
        }

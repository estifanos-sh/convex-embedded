from dataclasses import dataclass
import hashlib
import json
from pathlib import Path
import shutil
import tarfile
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import InvalidError, MissingError
from tool.release.manifest import Manifest
from tool.release.platform import Platform

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.release.mode import Mode


@dataclass(frozen=True, slots=True)
class Tarball:
    QUALIFY: ClassVar[Path] = Path(__file__).parents[1] / "node/qualify.mts"

    path: Path

    @property
    def listing(self) -> list[str]:
        with tarfile.open(self.path) as archive:
            return sorted(name.removeprefix("./") for name in archive.getnames())

    @property
    def digest(self) -> str:
        return hashlib.sha256(self.path.read_bytes()).hexdigest()

    @property
    def manifest(self) -> dict[str, object]:
        return json.loads(self.member("package.json"))

    def unpack(self, destination: Path) -> Path:
        """Extract the archive into `destination`; return its `package` directory."""
        destination.mkdir(parents=True, exist_ok=True)
        with tarfile.open(self.path) as archive:
            archive.extractall(destination, filter="data")
        return destination / "package"

    def member(self, name: str) -> str:
        with tarfile.open(self.path) as archive:
            member = archive.extractfile(f"package/{name}")
            if member is None:
                raise MissingError(what=f"{name} in the embedded tarball")
            return member.read().decode()

    def verify(self, mode: Mode) -> None:
        files = set(self.listing)
        manifest = Manifest(json.loads(self.member("package.json")))
        for name in sorted({*Manifest.REQUIRED, *manifest.exported}):
            if f"package/{name}" not in files:
                raise MissingError(what=f"required artifact {name} in the embedded tarball")
        manifest.verify(mode)
        manifest.pinned()
        Manifest.readme(self.member("README.md"))
        manifest.artifact(json.loads(self.member("dist/artifact.json")))
        if '"catalog:"' in json.dumps(manifest.data):
            raise InvalidError(
                what="the embedded tarball's dependency ranges",
                expected="resolved",
                received="catalog:",
            )

    def qualify(self, workspace: Workspace, shell: Shell, mode: Mode) -> None:
        """Install the exact archive into a fresh consumer outside the workspace, and import it.

        Neither a relative import nor a dependency can be satisfied by the checkout. It needs
        registry reads and never publish credentials.
        """
        self.verify(mode)
        convex = (json.loads(self.member("package.json")).get("peerDependencies") or {}).get(
            "convex",
        )
        package = Platform.PACKAGE
        with workspace.temporary("convex-embedded-tarball-qualification-") as out:
            consumer = Path(out)
            dependencies = {package: f"file:{self.path}", **({"convex": convex} if convex else {})}
            Manifest(
                {
                    "name": "convex-embedded-tarball-qualification",
                    "private": True,
                    "type": "module",
                    "dependencies": dependencies,
                },
            ).write(consumer / "package.json")
            shell.run("npm", "install", "--ignore-scripts", "--no-audit", "--no-fund", cwd=consumer)
            # A bare specifier resolves from the importing file, so the script sits in the consumer.
            script = consumer / self.QUALIFY.name
            shutil.copyfile(self.QUALIFY, script)
            shell.run("node", script, f"{package}/node", cwd=consumer)

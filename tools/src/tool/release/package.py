from dataclasses import dataclass
import json
import re
import shutil
import time
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.error import InvalidError, MismatchError, MissingError, RefusalError, ToolError
from tool.release.manifest import Manifest
from tool.release.platform import PLATFORMS, Platform
from tool.release.tarball import Tarball

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.release.catalog import Catalog
    from tool.release.mode import Mode

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Package:
    """The assembled package directory and the platform packages built beside it."""

    SECTIONS = ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies")
    ATTEMPTS: ClassVar[int] = 10
    PAUSE: ClassVar[float] = 3.0
    SEMVER: ClassVar[re.Pattern[str]] = re.compile(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z][0-9A-Za-z.-]*)?")

    directory: Path

    @property
    def path(self) -> Path:
        return self.directory / "package.json"

    def own(self, action: str) -> Manifest:
        manifest = Manifest.open(self.path)
        if manifest.data.get("name") != Platform.PACKAGE:
            raise RefusalError(
                action=f"{action} {manifest.data.get('name')}",
                reason=f"expected {Platform.PACKAGE}",
            )
        return manifest

    def stamp(self, version: str | None) -> None:
        """Stamp the version tsdown emits; every CI job that builds JavaScript starts fresh."""
        manifest = self.own("build")
        if version is None:
            return
        if not self.SEMVER.fullmatch(version):
            raise InvalidError(
                what="the embedded package build version",
                expected="semver",
                received=version,
            )
        manifest.data["version"] = version
        manifest.write(self.path)

    def prepare(self, catalog: Catalog, version: str | None) -> None:
        """Prepare the assembled copy without changing its public identity."""
        manifest = self.own("prepare")
        data = manifest.data
        if version is not None:
            data["version"] = version
        repository = Platform.REPOSITORY
        data["author"] = "estifanos-sh"
        data.setdefault("license", "MIT")
        data["repository"] = {"type": "git", "url": f"git+{repository}.git"}
        data["homepage"] = f"{repository}#readme"
        data["bugs"] = {"url": f"{repository}/issues"}
        data["publishConfig"] = {**data.get("publishConfig", {}), "access": "public"}
        self.resolve(catalog, data)
        # Exact, never a caret: a consumer must not pair this runtime with an addon built against
        # another wire contract, which the loader would refuse at open.
        if not manifest.version:
            raise MissingError(what="the embedded package version the platform addons are bound to")
        optional = dict(data.get("optionalDependencies") or {})
        for platform in PLATFORMS:
            optional[platform.name] = manifest.version
        data["optionalDependencies"] = optional
        for script in Manifest.LIFECYCLE:
            data.get("scripts", {}).pop(script, None)
        manifest.write(self.path)

    def resolve(self, catalog: Catalog, data: Json) -> None:
        """Replace every default `catalog:` range in `data` with the catalog's range."""
        for section in self.SECTIONS:
            dependencies = data.get(section)
            if dependencies is None:
                continue
            if not isinstance(dependencies, dict):
                raise InvalidError(what=f"embedded package {section}", expected="a dependency map")
            for name, spec in dependencies.items():
                if spec == "catalog:":
                    if name not in catalog.ranges:
                        raise MissingError(what=f"a default catalog range for {section}.{name}")
                    dependencies[name] = catalog.ranges[name]
                elif spec.startswith("catalog:"):
                    raise InvalidError(
                        what=f"{section}.{name}",
                        expected="the default catalog",
                        received=spec,
                    )

    def platforms(self) -> None:
        """Assemble one npm package per Node target, from the addons staged under `dist/native`."""
        version = Manifest.open(self.path).version
        if not version:
            raise MissingError(what="the embedded package version the platform addons are built at")
        root = self.directory / "npm"
        shutil.rmtree(root, ignore_errors=True)
        for platform in PLATFORMS:
            source = self.directory / "dist/native" / platform.target / Platform.ADDON
            if not source.exists() or source.stat().st_size == 0:
                raise MissingError(what=f"the {platform.target} Node addon at {source}")
            target = root / platform.target
            target.mkdir(parents=True)
            shutil.copyfile(source, target / Platform.ADDON)
            shutil.copyfile(self.directory / "LICENSE", target / "LICENSE")
            Manifest(platform.manifest(version)).write(target / "package.json")
            (target / "README.md").write_text(platform.readme(version))

    def verify_platforms(self, mode: Mode) -> None:
        root = Manifest.open(self.path)
        root.pinned()
        for platform in PLATFORMS:
            target = self.directory / "npm" / platform.target
            if not (target / "package.json").is_file():
                raise MissingError(
                    what=f"the {platform.name} package at {target} made by `release platforms`",
                )
            manifest = Manifest.open(target / "package.json").data
            if manifest.get("name") != platform.name:
                raise RefusalError(
                    action=f"publish {manifest.get('name')}",
                    reason=f"expected {platform.name}",
                )
            if manifest.get("version") != root.version:
                raise MismatchError(
                    what=f"{platform.name}'s version",
                    expected=root.version,
                    found=manifest.get("version"),
                )
            if manifest.get("os") != [platform.os] or manifest.get("cpu") != [platform.cpu]:
                raise MismatchError(
                    what=f"{platform.name}'s os/cpu",
                    expected=f"{platform.os}/{platform.cpu}",
                    found=f"{manifest.get('os')}/{manifest.get('cpu')}",
                )
            for name in (Platform.ADDON, "LICENSE", "README.md"):
                path = target / name
                if not path.is_file() or path.stat().st_size == 0:
                    raise MissingError(what=f"required artifact {name} in {platform.name}")
            Manifest({**manifest, "name": Platform.PACKAGE}).verify(mode)

    def verify(self, mode: Mode) -> None:
        manifest = Manifest.open(self.path)
        manifest.verify(mode)
        manifest.pinned()
        for name in sorted({*Manifest.REQUIRED, *manifest.exported}):
            path = self.directory / name
            if not path.is_file() or path.stat().st_size == 0:
                raise MissingError(what=f"required artifact {name} in the embedded package")
        Manifest.readme((self.directory / "README.md").read_text())
        manifest.artifact(json.loads((self.directory / "dist/artifact.json").read_text()))

    def pack(self, shell: Shell, destination: Path, mode: Mode) -> Tarball:
        self.verify(mode)
        tarball = Tarball(self.npm_pack(shell, self.directory, destination, "convex-embedded.tgz"))
        tarball.verify(mode)
        shell.output.result(tarball.path)
        return tarball

    def pack_platforms(self, shell: Shell, destination: Path, mode: Mode) -> None:
        self.verify_platforms(mode)
        for platform in PLATFORMS:
            shell.output.result(
                self.npm_pack(
                    shell,
                    self.directory / "npm" / platform.target,
                    destination,
                    f"convex-embedded-{platform.target}.tgz",
                ),
            )

    @staticmethod
    def npm_pack(shell: Shell, directory: Path, destination: Path, stable: str) -> Path:
        destination.mkdir(parents=True, exist_ok=True)
        before = set(destination.iterdir())
        shell.run(
            "npm",
            "pack",
            "--ignore-scripts",
            "--pack-destination",
            destination,
            cwd=directory,
        )
        created = [path for path in destination.glob("*.tgz") if path not in before]
        if len(created) != 1:
            raise MismatchError(
                what=f"the tarballs npm pack created in {directory}",
                expected=1,
                found=len(created),
            )
        return created[0].rename(destination / stable)

    def published(self, shell: Shell, specifier: str, *, attempts: int = ATTEMPTS) -> None:
        """Require npm to render exactly the README of this verified directory.

        The registry stores a new version's README a few seconds after the publish returns, so a
        miss is asked again, `PAUSE` apart, until `attempts` run out.
        """
        for attempt in range(1, attempts + 1):
            try:
                self.readme(shell, specifier)
            except ToolError:
                if attempt == attempts:
                    raise
                time.sleep(self.PAUSE)
            else:
                return

    def readme(self, shell: Shell, specifier: str) -> None:
        answer = shell.capture("npm", "view", specifier, "readme", "--json")
        published = json.loads(answer.stdout) if answer.returncode == 0 and answer.stdout else None
        if not isinstance(published, str):
            raise MissingError(what=f"the README npm returns for {specifier}")
        Manifest.readme(published)
        if published != (self.directory / "README.md").read_text():
            raise MismatchError(
                what=f"the npm README for {specifier}",
                expected="the assembled package's",
                found="different",
            )

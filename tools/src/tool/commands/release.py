import argparse
import json
import re
import shutil
import subprocess
import tarfile
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Self

from tool.core.command import Commands, command
from tool.core.shell import Failure, Shell
from tool.core.workspace import Workspace

type Json = dict[str, Any]

PACKAGE = "@estifanos-sh/convex-embedded"
REPOSITORY = "https://github.com/estifanos-sh/convex-embedded"
LIFECYCLE = ("install", "postinstall", "prepack", "prepare", "prepublishOnly")
MODES = ("verify", "preview", "prerelease", "release")
SECTIONS = ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies")
ADDON = "convex-embedded.node"
README = (
    "# Embedded",
    f"`{PACKAGE}`",
    "## Install",
    "## Configure Convex",
    "## Define data",
    "## Configure Vite",
    "## Create a browser client",
)
SEMVER = re.compile(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z][0-9A-Za-z.-]*)?")
# Every prebuilt the npm tarball must carry.
REQUIRED = tuple(
    sorted(
        [
            "ConvexEmbeddedNative.podspec",
            "LICENSE",
            "README.md",
            "android/build.gradle",
            "android/src/main/AndroidManifest.xml",
            "android/src/main/java/dev/convex/embedded/mobile/Native.kt",
            "android/src/main/java/expo/modules/convexembedded/ConvexEmbeddedNativeModule.kt",
            "dist/browser-embedded.mjs",
            "dist/browser.mjs",
            "dist/artifact.json",
            "dist/expo/index.mjs",
            "dist/node.mjs",
            "dist/thread/browser-worker.mjs",
            "dist/wasm/index.wasm",
            "dist/wasm/memory.json",
            "expo-module.config.json",
            "ios/ConvexEmbeddedNativeModule.swift",
            *(
                f"native/android/{abi}/libconvex_embedded_mobile.so"
                for abi in ("arm64-v8a", "armeabi-v7a", "x86", "x86_64")
            ),
            "native/apple/ConvexEmbedded.xcframework/Info.plist",
            *(
                f"native/apple/ConvexEmbedded.xcframework/{slice}/{name}"
                for slice in ("ios-arm64", "ios-arm64-simulator")
                for name in (
                    "Headers/convex_embedded_mobile.h",
                    "Headers/module.modulemap",
                    "libconvex_embedded_mobile.a",
                )
            ),
        ]
    )
)


@dataclass(frozen=True)
class Platform:
    """A Node target with its own npm package. `os`, `cpu` and `libc` let the installer's
    resolver keep exactly one of the root package's optional dependencies."""

    target: str
    os: str
    cpu: str
    libc: str | None = None

    @property
    def name(self) -> str:
        return f"{PACKAGE}-{self.target}"

    def manifest(self, version: str) -> Json:
        return {
            "name": self.name,
            "version": version,
            "description": f"Prebuilt {self.target} Node addon for {PACKAGE}.",
            "author": "estifanos-sh",
            "license": "MIT",
            "repository": {"type": "git", "url": f"git+{REPOSITORY}.git"},
            "homepage": f"{REPOSITORY}#readme",
            "bugs": {"url": f"{REPOSITORY}/issues"},
            "main": ADDON,
            "exports": {
                ".": f"./{ADDON}",
                f"./{ADDON}": f"./{ADDON}",
                "./package.json": "./package.json",
            },
            "files": [ADDON, "LICENSE", "README.md"],
            "os": [self.os],
            "cpu": [self.cpu],
            **({"libc": [self.libc]} if self.libc else {}),
            "engines": {"node": ">=20.19.0"},
            "publishConfig": {"access": "public"},
        }

    def readme(self, version: str) -> str:
        return (
            f"# {self.name}\n\n"
            f"Prebuilt `{self.target}` Node addon for [`{PACKAGE}`]({REPOSITORY}#readme) "
            f"{version}.\n\n"
            f"Install `{PACKAGE}` instead; npm selects this package automatically through `os`, "
            "`cpu`, and `libc`.\n"
        )


PLATFORMS = (
    Platform("darwin-arm64", "darwin", "arm64"),
    Platform("linux-arm64-gnu", "linux", "arm64", "glibc"),
    Platform("linux-x64-gnu", "linux", "x64", "glibc"),
    Platform("win32-x64", "win32", "x64"),
)


@dataclass(frozen=True)
class Catalog:
    """The flat default pnpm catalog, read without a YAML parser."""

    ranges: dict[str, str]

    @classmethod
    def open(cls, root: Path) -> Self:
        ranges: dict[str, str] = {}
        active = False
        for line in (root / "pnpm-workspace.yaml").read_text().split("\n"):
            if line == "catalog:":
                active = True
                continue
            if not active:
                continue
            if re.match(r"\S", line):
                break
            entry = re.match(r'^  (?:("[^"]+")|([^:#][^:]*)):\s*(\S.*?)\s*$', line)
            if entry is None:
                continue
            name = entry[1][1:-1] if entry[1] is not None else entry[2].strip()
            spec = re.sub(r"\s+#.*$", "", entry[3]).strip()
            if spec:
                ranges[name] = spec
        return cls(ranges)


@dataclass(frozen=True)
class Manifest:
    """A `package.json` and the release rules it must meet."""

    data: Json

    @classmethod
    def open(cls, path: Path) -> Self:
        return cls(json.loads(path.read_text()))

    def write(self, path: Path) -> None:
        path.write_text(f"{json.dumps(self.data, indent=2, ensure_ascii=False)}\n")

    @property
    def version(self) -> str | None:
        return self.data.get("version")

    @property
    def exported(self) -> list[str]:
        files: set[str] = set()
        pending: list[object] = [self.data.get("exports")]
        while pending:
            value = pending.pop()
            if isinstance(value, str) and value.startswith("./"):
                files.add(value[2:])
            elif isinstance(value, dict):
                pending.extend(value.values())
            elif isinstance(value, list):
                pending.extend(value)
        return sorted(files)

    def verify(self, mode: str) -> None:
        name, version = self.data.get("name"), self.version or ""
        if name != PACKAGE:
            raise Failure(f"Refusing to publish {name}; only {PACKAGE} is allowed.")
        if REPOSITORY not in json.dumps(self.data.get("repository"), separators=(",", ":")):
            raise Failure(f"Embedded package repository must be {REPOSITORY}.")
        for script in LIFECYCLE:
            if (self.data.get("scripts") or {}).get(script):
                raise Failure(f"Embedded package must not publish the {script} lifecycle script.")
        stable = re.fullmatch(r"\d+\.\d+\.\d+", version) and version != "0.0.0"
        if mode == "release" and not stable:
            raise Failure(
                f"Embedded releases require a nonzero stable x.y.z version; received {version}."
            )
        prerelease = re.fullmatch(r"\d+\.\d+\.\d+-[0-9A-Za-z][0-9A-Za-z.-]*", version)
        if mode == "prerelease" and not prerelease:
            raise Failure(
                f"Embedded prereleases require an x.y.z-prerelease version; received {version}."
            )

    def pinned(self) -> None:
        """Every platform addon is an optional dependency at exactly this version."""
        optional = self.data.get("optionalDependencies") or {}
        for platform in PLATFORMS:
            found = optional.get(platform.name)
            if found != self.version:
                raise Failure(
                    f"Embedded package must depend on {platform.name}@{self.version}; found {found}."
                )

    def artifact(self, artifact: object) -> None:
        """The emitted artifact record proves the runtime was built at this version."""
        if not isinstance(artifact, dict) or artifact.get("packageVersion") != self.version:
            raise Failure(
                f"Embedded artifact version does not match package manifest version {self.version}."
            )

    @staticmethod
    def readme(text: str) -> None:
        """npm's package page stays self-contained while the documentation site does not exist."""
        for section in README:
            if section not in text:
                raise Failure(f"Embedded package README is missing required section: {section}")


@dataclass(frozen=True)
class Tarball:
    path: Path

    @property
    def listing(self) -> list[str]:
        with tarfile.open(self.path) as archive:
            return sorted(name.removeprefix("./") for name in archive.getnames())

    def member(self, name: str) -> str:
        with tarfile.open(self.path) as archive:
            member = archive.extractfile(f"package/{name}")
            if member is None:
                raise Failure(f"Embedded tarball has no {name}")
            return member.read().decode()

    def verify(self, mode: str) -> None:
        files = set(self.listing)
        manifest = Manifest(json.loads(self.member("package.json")))
        for name in sorted({*REQUIRED, *manifest.exported}):
            if f"package/{name}" not in files:
                raise Failure(f"Embedded tarball is missing required artifact: {name}")
        manifest.verify(mode)
        manifest.pinned()
        Manifest.readme(self.member("README.md"))
        manifest.artifact(json.loads(self.member("dist/artifact.json")))
        if '"catalog:"' in json.dumps(manifest.data):
            raise Failure("Embedded tarball contains unresolved pnpm catalog dependency ranges.")

    def qualify(self, shell: Shell, mode: str) -> None:
        """Installs the exact archive into a fresh consumer outside the workspace, so neither a
        relative import nor a dependency can be satisfied by the checkout. It needs registry
        reads and never publish credentials."""
        self.verify(mode)
        convex = (json.loads(self.member("package.json")).get("peerDependencies") or {}).get(
            "convex"
        )
        with tempfile.TemporaryDirectory(prefix="convex-embedded-tarball-qualification-") as out:
            consumer = Path(out)
            dependencies = {PACKAGE: f"file:{self.path}", **({"convex": convex} if convex else {})}
            Manifest(
                {
                    "name": "convex-embedded-tarball-qualification",
                    "private": True,
                    "type": "module",
                    "dependencies": dependencies,
                }
            ).write(consumer / "package.json")
            shell.run("npm", "install", "--ignore-scripts", "--no-audit", "--no-fund", cwd=consumer)
            shell.run(
                "node",
                "--input-type=module",
                "--eval",
                f"await import({json.dumps(f'{PACKAGE}/node')});",
                cwd=consumer,
            )


@dataclass(frozen=True)
class Package:
    """The assembled package directory and the platform packages built beside it."""

    directory: Path

    @property
    def path(self) -> Path:
        return self.directory / "package.json"

    def own(self, action: str) -> Manifest:
        manifest = Manifest.open(self.path)
        if manifest.data.get("name") != PACKAGE:
            raise Failure(
                f"Refusing to {action} {manifest.data.get('name')}; expected package {PACKAGE}."
            )
        return manifest

    def stamp(self, version: str | None) -> None:
        """The version tsdown emits; every CI job that builds JavaScript starts fresh."""
        manifest = self.own("build")
        if version is None:
            return
        if not SEMVER.fullmatch(version):
            raise Failure(f"Embedded package build version must be semver; received {version}.")
        manifest.data["version"] = version
        manifest.write(self.path)

    def prepare(self, catalog: Catalog, version: str | None) -> None:
        """Prepares the assembled copy without changing its public identity."""
        manifest = self.own("prepare")
        data = manifest.data
        if version is not None:
            data["version"] = version
        data["author"] = "estifanos-sh"
        data.setdefault("license", "MIT")
        data["repository"] = {"type": "git", "url": f"git+{REPOSITORY}.git"}
        data["homepage"] = f"{REPOSITORY}#readme"
        data["bugs"] = {"url": f"{REPOSITORY}/issues"}
        data["publishConfig"] = {**data.get("publishConfig", {}), "access": "public"}
        for section in SECTIONS:
            dependencies = data.get(section)
            if dependencies is None:
                continue
            if not isinstance(dependencies, dict):
                raise Failure(f"Embedded package {section} must be a dependency map.")
            for name, spec in dependencies.items():
                if spec == "catalog:":
                    if name not in catalog.ranges:
                        raise Failure(
                            f"Embedded package {section}.{name} has no default catalog range."
                        )
                    dependencies[name] = catalog.ranges[name]
                elif spec.startswith("catalog:"):
                    raise Failure(
                        f"Embedded package {section}.{name} uses an unsupported named pnpm "
                        "catalog range."
                    )
        # Exact, never a caret: a consumer must not pair this runtime with an addon built against
        # another wire contract, which the loader would refuse at open.
        if not manifest.version:
            raise Failure("Embedded package must carry a version before binding platform addons.")
        optional = dict(data.get("optionalDependencies") or {})
        for platform in PLATFORMS:
            optional[platform.name] = manifest.version
        data["optionalDependencies"] = optional
        for script in LIFECYCLE:
            data.get("scripts", {}).pop(script, None)
        manifest.write(self.path)

    def platforms(self) -> None:
        """One npm package per Node target, from the addons staged under `dist/native`."""
        version = Manifest.open(self.path).version
        if not version:
            raise Failure(
                "Embedded package must carry a version before assembling platform addons."
            )
        root = self.directory / "npm"
        shutil.rmtree(root, ignore_errors=True)
        for platform in PLATFORMS:
            source = self.directory / "dist/native" / platform.target / ADDON
            if not source.exists() or source.stat().st_size == 0:
                raise Failure(
                    f"Embedded package is missing the {platform.target} Node addon: {source}"
                )
            target = root / platform.target
            target.mkdir(parents=True)
            shutil.copyfile(source, target / ADDON)
            shutil.copyfile(self.directory / "LICENSE", target / "LICENSE")
            Manifest(platform.manifest(version)).write(target / "package.json")
            (target / "README.md").write_text(platform.readme(version))

    def verify_platforms(self, mode: str) -> None:
        root = Manifest.open(self.path)
        root.pinned()
        for platform in PLATFORMS:
            target = self.directory / "npm" / platform.target
            manifest = Manifest.open(target / "package.json").data
            if manifest.get("name") != platform.name:
                raise Failure(
                    f"Refusing to publish {manifest.get('name')}; expected {platform.name}."
                )
            if manifest.get("version") != root.version:
                raise Failure(
                    f"{platform.name} is at {manifest.get('version')}; expected {root.version}."
                )
            if manifest.get("os") != [platform.os] or manifest.get("cpu") != [platform.cpu]:
                raise Failure(f"{platform.name} does not select {platform.os}/{platform.cpu}.")
            for name in (ADDON, "LICENSE", "README.md"):
                path = target / name
                if not path.is_file() or path.stat().st_size == 0:
                    raise Failure(f"{platform.name} is missing required artifact: {name}")
            Manifest({**manifest, "name": PACKAGE}).verify(mode)

    def verify(self, mode: str) -> None:
        manifest = Manifest.open(self.path)
        manifest.verify(mode)
        manifest.pinned()
        for name in sorted({*REQUIRED, *manifest.exported}):
            path = self.directory / name
            if not path.is_file() or path.stat().st_size == 0:
                raise Failure(f"Embedded package is missing required artifact: {name}")
        Manifest.readme((self.directory / "README.md").read_text())
        manifest.artifact(json.loads((self.directory / "dist/artifact.json").read_text()))

    def pack(self, shell: Shell, destination: Path, mode: str) -> Tarball:
        self.verify(mode)
        tarball = Tarball(self.npm_pack(shell, self.directory, destination, "convex-embedded.tgz"))
        tarball.verify(mode)
        print(tarball.path)
        return tarball

    def pack_platforms(self, shell: Shell, destination: Path, mode: str) -> None:
        self.verify_platforms(mode)
        for platform in PLATFORMS:
            print(
                self.npm_pack(
                    shell,
                    self.directory / "npm" / platform.target,
                    destination,
                    f"convex-embedded-{platform.target}.tgz",
                )
            )

    @staticmethod
    def npm_pack(shell: Shell, directory: Path, destination: Path, stable: str) -> Path:
        destination.mkdir(parents=True, exist_ok=True)
        before = set(destination.iterdir())
        shell.run(
            "npm", "pack", "--ignore-scripts", "--pack-destination", destination, cwd=directory
        )
        created = [path for path in destination.glob("*.tgz") if path not in before]
        if len(created) != 1:
            raise Failure(
                f"expected npm pack in {directory} to create one tarball, found {len(created)}"
            )
        return created[0].rename(destination / stable)

    def published(self, specifier: str) -> None:
        """npm renders exactly the README of this verified directory."""
        answer = subprocess.run(
            ["npm", "view", specifier, "readme", "--json"],
            capture_output=True,
            text=True,
            check=False,
        )
        published = json.loads(answer.stdout) if answer.returncode == 0 and answer.stdout else None
        if not isinstance(published, str):
            raise Failure(f"npm did not return a README for {specifier}.")
        Manifest.readme(published)
        if published != (self.directory / "README.md").read_text():
            raise Failure(f"npm README for {specifier} does not match the assembled package.")


class Command:
    """`tool release`: assemble, verify, pack and qualify the npm packages. Publishing itself
    stays in `publish.yml`, which runs these steps."""

    @classmethod
    def register(cls, commands: Commands) -> None:
        parser = command(
            commands,
            "release",
            "Assemble, verify, pack and qualify the npm packages (publishing stays in CI).",
            cls().run,
        )
        parser.add_argument("--dir", type=Path, help="the package directory (default: the package)")
        steps = parser.add_subparsers(dest="step", required=True, metavar="<step>")
        for name, help, arguments in (
            ("build-version", "Stamp the version tsdown emits.", ("--version",)),
            (
                "prepare",
                "Resolve catalogs, pin platform addons, strip lifecycle scripts.",
                ("--version",),
            ),
            ("platforms", "Assemble one npm package per Node target from dist/native.", ()),
            ("verify-platforms", "Verify the platform packages.", ("mode",)),
            (
                "pack-platforms",
                "Verify and npm-pack the platform packages.",
                ("destination", "mode"),
            ),
            ("verify", "Verify the assembled package directory.", ("mode",)),
            (
                "pack",
                "Verify and npm-pack the package, then verify the tarball.",
                ("destination", "mode"),
            ),
            ("verify-tarball", "Verify a packed tarball.", ("tarball", "mode")),
            (
                "qualify",
                "Install a packed tarball into a fresh consumer and import it.",
                ("tarball", "mode"),
            ),
            ("published-readme", "Verify npm renders the package's README.", ("specifier",)),
        ):
            step = steps.add_parser(name, help=help, description=help)
            for argument in arguments:
                match argument:
                    case "mode":
                        step.add_argument("mode", choices=MODES)
                    case "destination" | "tarball":
                        step.add_argument(argument, type=Path)
                    case _:
                        step.add_argument(argument)

    def run(self, args: argparse.Namespace, workspace: Workspace, shell: Shell) -> None:
        package = Package((args.dir or workspace.package).resolve())
        version = (getattr(args, "version", None) or "").strip() or None
        match args.step:
            case "build-version":
                package.stamp(version)
            case "prepare":
                package.prepare(Catalog.open(workspace.root), version)
            case "platforms":
                package.platforms()
            case "verify-platforms":
                package.verify_platforms(args.mode)
            case "pack-platforms":
                package.pack_platforms(shell, args.destination.resolve(), args.mode)
            case "verify":
                package.verify(args.mode)
            case "pack":
                package.pack(shell, args.destination.resolve(), args.mode)
            case "verify-tarball":
                Tarball(args.tarball.resolve()).verify(args.mode)
            case "qualify":
                Tarball(args.tarball.resolve()).qualify(shell, args.mode)
            case "published-readme":
                package.published(args.specifier)

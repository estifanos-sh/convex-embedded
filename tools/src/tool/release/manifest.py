import json
import re
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.core.error import ToolError
from tool.release.mode import Mode
from tool.release.platform import PLATFORMS, Platform

if TYPE_CHECKING:
    from pathlib import Path

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Manifest:
    """A `package.json` and the release rules it must meet."""

    LIFECYCLE = ("install", "postinstall", "prepack", "prepare", "prepublishOnly")
    README = (
        "# Embedded",
        f"`{Platform.PACKAGE}`",
        "## Install",
        "## Configure Convex",
        "## Define data",
        "## Configure Vite",
        "## Create a browser client",
    )
    # Every prebuilt the npm tarball must carry.
    REQUIRED: ClassVar[tuple[str, ...]] = tuple(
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
                    f"native/apple/ConvexEmbedded.xcframework/{variant}/{name}"
                    for variant in ("ios-arm64", "ios-arm64-simulator")
                    for name in (
                        "Headers/convex_embedded_mobile.h",
                        "Headers/module.modulemap",
                        "libconvex_embedded_mobile.a",
                    )
                ),
            ]
        )
    )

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

    def verify(self, mode: Mode) -> None:
        name, version = self.data.get("name"), self.version or ""
        if name != Platform.PACKAGE:
            raise ToolError(f"Refusing to publish {name}; only {Platform.PACKAGE} is allowed.")
        repository = json.dumps(self.data.get("repository"), separators=(",", ":"))
        if Platform.REPOSITORY not in repository:
            raise ToolError(f"Embedded package repository must be {Platform.REPOSITORY}.")
        for script in self.LIFECYCLE:
            if (self.data.get("scripts") or {}).get(script):
                raise ToolError(f"Embedded package must not publish the {script} lifecycle script.")
        stable = re.fullmatch(r"\d+\.\d+\.\d+", version) and version != "0.0.0"
        if mode == Mode.RELEASE and not stable:
            raise ToolError(
                f"Embedded releases require a nonzero stable x.y.z version; received {version}."
            )
        prerelease = re.fullmatch(r"\d+\.\d+\.\d+-[0-9A-Za-z][0-9A-Za-z.-]*", version)
        if mode == Mode.PRERELEASE and not prerelease:
            raise ToolError(
                f"Embedded prereleases require an x.y.z-prerelease version; received {version}."
            )

    def pinned(self) -> None:
        """Require every platform addon as an optional dependency at exactly this version."""
        optional = self.data.get("optionalDependencies") or {}
        for platform in PLATFORMS:
            found = optional.get(platform.name)
            if found != self.version:
                raise ToolError(
                    f"Embedded package must depend on {platform.name}@{self.version}; found {found}."
                )

    def artifact(self, artifact: object) -> None:
        """Require the emitted artifact record to prove the runtime was built at this version."""
        if not isinstance(artifact, dict) or artifact.get("packageVersion") != self.version:
            raise ToolError(
                f"Embedded artifact version does not match package manifest version {self.version}."
            )

    @classmethod
    def readme(cls, text: str) -> None:
        """Require npm's package page to stay self-contained while the documentation site does not exist."""
        for section in cls.README:
            if section not in text:
                raise ToolError(f"Embedded package README is missing required section: {section}")

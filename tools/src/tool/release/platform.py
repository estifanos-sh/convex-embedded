from dataclasses import dataclass
from typing import Any, ClassVar

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Platform:
    """A Node target with its own npm package.

    `os`, `cpu` and `libc` let the installer's resolver keep exactly one of the root package's
    optional dependencies.
    """

    PACKAGE: ClassVar[str] = "@estifanos-sh/convex-embedded"
    REPOSITORY: ClassVar[str] = "https://github.com/estifanos-sh/convex-embedded"
    ADDON: ClassVar[str] = "convex-embedded.node"

    target: str
    os: str
    cpu: str
    libc: str | None = None

    @property
    def name(self) -> str:
        return f"{self.PACKAGE}-{self.target}"

    def manifest(self, version: str) -> Json:
        addon, repository = self.ADDON, self.REPOSITORY
        return {
            "name": self.name,
            "version": version,
            "description": f"Prebuilt {self.target} Node addon for {self.PACKAGE}.",
            "author": "estifanos-sh",
            "license": "MIT",
            "repository": {"type": "git", "url": f"git+{repository}.git"},
            "homepage": f"{repository}#readme",
            "bugs": {"url": f"{repository}/issues"},
            "main": addon,
            "exports": {
                ".": f"./{addon}",
                f"./{addon}": f"./{addon}",
                "./package.json": "./package.json",
            },
            "files": [addon, "LICENSE", "README.md"],
            "os": [self.os],
            "cpu": [self.cpu],
            **({"libc": [self.libc]} if self.libc else {}),
            "engines": {"node": ">=20.19.0"},
            "publishConfig": {"access": "public"},
        }

    def readme(self, version: str) -> str:
        return (
            f"# {self.name}\n\n"
            f"Prebuilt `{self.target}` Node addon for [`{self.PACKAGE}`]({self.REPOSITORY}#readme) "
            f"{version}.\n\n"
            f"Install `{self.PACKAGE}` instead; npm selects this package automatically through "
            "`os`, `cpu`, and `libc`.\n"
        )


PLATFORMS = (
    Platform("darwin-arm64", "darwin", "arm64"),
    Platform("linux-arm64-gnu", "linux", "arm64", "glibc"),
    Platform("linux-x64-gnu", "linux", "x64", "glibc"),
    Platform("win32-x64", "win32", "x64"),
)

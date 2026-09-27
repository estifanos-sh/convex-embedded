from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.release.package import Package

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Registry:
    """The npm registry as the release steps read it; nothing here publishes."""

    shell: Shell

    def holds(self, specifier: str) -> bool:
        return self.shell.succeeds("npm", "view", specifier, "version", "--json")

    def repack(self, directory: Path, destination: Path) -> Path:
        return Package.npm_pack(self.shell, directory, destination, "convex-embedded.tgz")

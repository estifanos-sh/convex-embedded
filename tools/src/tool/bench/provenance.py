from dataclasses import dataclass
import json
import os
import platform
import sys
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Provenance:
    """What a report was measured on: the source, the toolchain, the machine and the options."""

    source: dict[str, object]
    versions: dict[str, str]
    machine: dict[str, object]
    config: dict[str, str]

    # The packages whose versions decide what a race measures, read from the bench's install.
    PACKAGES: ClassVar[tuple[str, ...]] = (
        "@tursodatabase/database-wasm",
        "playwright",
        "vite-plus",
        "vitest",
        "convex",
    )

    @classmethod
    def open(cls, shell: Shell, workspace: Workspace, config: dict[str, str]) -> Provenance:
        return cls(
            source=cls.revision(shell, workspace.root),
            versions=cls.installed(workspace.package)
            | {"node": shell.read("node", "--version", check=False).strip()},
            machine=cls.host(shell),
            config=dict(config),
        )

    @staticmethod
    def revision(shell: Shell, root: Path) -> dict[str, object]:
        """Return the working-copy commit and change, and whether it holds changes."""
        template = 'commit_id ++ " " ++ change_id ++ " " ++ if(empty, "clean", "dirty")'
        read = shell.read(
            "jj",
            "log",
            "--ignore-working-copy",
            "-r",
            "@",
            "--no-graph",
            "-T",
            template,
            cwd=root,
            check=False,
        ).split()
        if len(read) != len(("commit", "change", "state")):
            return {"commit": "unknown"}
        commit, change, state = read
        return {"commit": commit, "change": change, "dirty": state == "dirty"}

    @classmethod
    def installed(cls, package: Path) -> dict[str, str]:
        versions: dict[str, str] = {}
        for name in cls.PACKAGES:
            try:
                manifest = json.loads(
                    (package / "node_modules" / name / "package.json").read_text(),
                )
                versions[name] = str(manifest["version"])
            except OSError, ValueError, KeyError:
                versions[name] = "absent"
        return versions

    @staticmethod
    def host(shell: Shell) -> dict[str, object]:
        machine: dict[str, object] = {
            "platform": platform.platform(),
            "machine": platform.machine(),
            "cpus": os.cpu_count(),
            "python": sys.version.split()[0],
        }
        if sys.platform == "darwin":
            machine["cpu"] = shell.read("sysctl", "-n", "machdep.cpu.brand_string", check=False)
            machine["memory"] = shell.read("sysctl", "-n", "hw.memsize", check=False).strip()
            machine["power"] = shell.read("pmset", "-g", "batt", check=False).split("\n")[0]
        return {
            key: value.strip() if isinstance(value, str) else value
            for key, value in machine.items()
        }

    def encode(self) -> dict[str, object]:
        return {
            "source": self.source,
            "versions": self.versions,
            "machine": self.machine,
            "config": self.config,
        }

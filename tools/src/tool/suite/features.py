from dataclasses import dataclass
from enum import StrEnum
import json
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Backend(StrEnum):
    """The storage backend a Rust build keeps the store on."""

    TURSO = "turso"
    LSM = "lsm"


@dataclass(frozen=True, slots=True)
class Features:
    """Every feature of the workspace's crates except the backend switch.

    `--all-features` would turn on `lsm`, which moves the store off the SQL database, so a test
    run names every other feature and adds `lsm` only for the backend it asks for.
    """

    named: tuple[str, ...]

    SWITCH = "lsm"

    @classmethod
    def open(cls, shell: Shell) -> Features:
        metadata = json.loads(shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"))
        members = set(metadata["workspace_members"])
        named = tuple(
            f"{package['name']}/{feature}"
            for package in metadata["packages"]
            if package["id"] in members
            for feature in sorted(package["features"])
            if feature not in {"default", cls.SWITCH}
        )
        return cls(named)

    def selection(self, backend: Backend) -> tuple[str, ...]:
        """Return the cargo arguments selecting the workspace with its features on `backend`."""
        chosen = (f"storage/{self.SWITCH}",) if backend is Backend.LSM else ()
        return ("--workspace", "--features", ",".join((*self.named, *chosen)), "--locked")

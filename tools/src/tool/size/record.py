"""Main's last size report, the reference every report compares against."""

import json
from pathlib import Path
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Record:
    """The integration checkout's `target/tool/size`, which no lane's checkout holds a copy of.

    `main.json` is the last full report taken over main's tree; it is not tracked.
    """

    def __init__(self, directory: Path) -> None:
        self.directory = directory

    @classmethod
    def open(cls, shell: Shell) -> Record:
        root = shell.read("jj", "workspace", "root", "--name", "default").strip()
        return cls(Path(root) / "target/tool/size")

    @property
    def report(self) -> dict[str, Any] | None:
        return self.load("main.json")

    def keep(self, report: dict[str, Any]) -> None:
        self.save("main.json", report)

    def load(self, name: str) -> dict[str, Any] | None:
        path = self.directory / name
        try:
            loaded = json.loads(path.read_text())
        except OSError, ValueError:
            return None
        return loaded if isinstance(loaded, dict) else None

    def save(self, name: str, value: dict[str, Any]) -> None:
        self.directory.mkdir(parents=True, exist_ok=True)
        (self.directory / name).write_text(json.dumps(value, indent=2) + "\n")

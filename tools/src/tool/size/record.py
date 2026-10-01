"""Main's last size measurements, the reference every report and landing compares against."""

import json
from pathlib import Path
from typing import TYPE_CHECKING, Any

from tool.size.entry import Entry

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Record:
    """The integration checkout's `target/tool/size`, which no lane's checkout holds a copy of.

    `main.json` is the last full report taken over main's tree; `shipped.json` the browser module
    main last shipped, which a landing that built it measures. Neither is tracked.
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

    @property
    def shipped(self) -> dict[str, Any] | None:
        return self.load("shipped.json")

    def keep(self, report: dict[str, Any]) -> None:
        self.save("main.json", report)
        if wasm := report.get("wasm"):
            self.ship(report["change"], wasm["artifact"])

    def ship(self, change: str, artifact: dict[str, int]) -> None:
        self.save("shipped.json", {"change": change, **artifact})

    @staticmethod
    def moved(now: dict[str, int], then: dict[str, Any] | None) -> str:
        """Return one line: the browser module's brotli and raw bytes, and their move since then."""

        def size(kind: str) -> str:
            line = f"{Entry.human(now[kind])} {kind}"
            if then is None or kind not in then:
                return line
            moved = now[kind] - then[kind]
            return f"{line} ({'+' if moved >= 0 else '-'}{Entry.human(abs(moved))})"

        since = f" since main {then['change']}" if then else ", main's first measurement"
        return f"size: browser wasm {size('brotli')}, {size('raw')}{since}"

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

from dataclasses import dataclass
from typing import Any, ClassVar


@dataclass(frozen=True, slots=True)
class Row:
    name: str
    size: int
    count: int
    # The bytes main's last report held, when there is one to compare against.
    before: int | None
    # Whether opening the row descends a level.
    opens: bool = False
    # Whether the row stands for the functions too small to list, which sorts last.
    rest: bool = False

    @property
    def delta(self) -> int:
        return 0 if self.before is None else self.size - self.before


class Drill:
    """Where the Size screen stands in a size report: the artifact, the view, the level, the order.

    The code view descends from crates to a crate's modules to a module's functions; the
    generics view lists the bodies compiled many times; the movers view what moved since main.
    """

    PARTS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("wasm", "Browser WASM"),
        ("native", "Node addon"),
    )
    VIEWS: ClassVar[tuple[str, ...]] = ("code", "generics", "movers")
    ORDERS: ClassVar[tuple[str, ...]] = ("bytes", "delta", "name", "count")
    LEVELS: ClassVar[tuple[str, ...]] = ("crates", "modules", "functions")

    def __init__(self, report: dict[str, Any]) -> None:
        self.report = report
        self.parts = tuple(part for part in self.PARTS if report.get(part[0]))
        self.part = 0
        self.view = 0
        self.order = 0
        self.path: list[str] = []

    @property
    def data(self) -> dict[str, Any]:
        return self.report[self.parts[self.part][0]] if self.parts else {}

    @property
    def title(self) -> str:
        return self.parts[self.part][1] if self.parts else ""

    @property
    def crumbs(self) -> tuple[str, ...]:
        view = self.VIEWS[self.view]
        if view != "code":
            return (view,)
        return (self.LEVELS[len(self.path)], *self.path)

    @property
    def since(self) -> str:
        return self.report.get("delta", {}).get("against", "")

    def rows(self) -> list[Row]:
        view = self.VIEWS[self.view]
        rows = (
            self.code()
            if view == "code"
            else self.generics()
            if view == "generics"
            else self.movers()
        )
        order = self.ORDERS[self.order]
        keys = {
            "bytes": lambda row: (-row.size, row.name),
            "delta": lambda row: (-abs(row.delta), row.name),
            "name": lambda row: (row.name, 0),
            "count": lambda row: (-row.count, row.name),
        }
        return sorted(rows, key=lambda row: (row.rest, keys[order](row)))

    def code(self) -> list[Row]:
        data = self.data
        if not data:
            return []
        if not self.path:
            return [self.row(row, opens=True) for row in data["crates"]]
        if len(self.path) == 1:
            return [
                self.row(row, opens=True) for row in data["modules"] if row["crate"] == self.path[0]
            ]
        module = self.path[1]
        rows = [
            self.row({**row, "count": 1}) for row in data["functions"] if row["module"] == module
        ]
        whole = next((row for row in data["modules"] if row["name"] == module), None)
        if whole is not None:
            rest = whole["size"] - sum(row.size for row in rows)
            smaller = whole["count"] - len(rows)
            if smaller > 0:
                name = f"{smaller:,} functions under {data['listed']:,} bytes"
                rows.append(Row(name, rest, smaller, None, rest=True))
        return rows

    def generics(self) -> list[Row]:
        return [
            Row(group["name"], group["size"], group["count"], None)
            for group in self.data.get("monomorphs", [])
        ]

    def movers(self) -> list[Row]:
        parts = self.report.get("delta", {}).get("parts", {})
        moved = parts.get(self.parts[self.part][0], {}) if self.parts else {}
        return [
            Row(f"{mover['kind']}  {mover['name']}", mover["after"], 1, mover["before"])
            for mover in moved.get("movers", [])
        ]

    @staticmethod
    def row(row: dict[str, Any], *, opens: bool = False) -> Row:
        return Row(row["name"], row["size"], row.get("count", 1), row.get("before"), opens)

    def open(self, name: str) -> bool:
        """Descend into the row named `name`; return whether there was a level below it."""
        if self.VIEWS[self.view] != "code" or len(self.path) >= len(self.LEVELS) - 1:
            return False
        if not any(row.name == name and row.opens for row in self.code()):
            return False
        self.path.append(name)
        return True

    def up(self) -> bool:
        if not self.path:
            return False
        self.path.pop()
        return True

    def cycle(self, what: str) -> None:
        if what == "part" and self.parts:
            self.part = (self.part + 1) % len(self.parts)
            self.path.clear()
        elif what == "view":
            self.view = (self.view + 1) % len(self.VIEWS)
        elif what == "order":
            self.order = (self.order + 1) % len(self.ORDERS)

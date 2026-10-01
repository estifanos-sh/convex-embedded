"""What moved between two size reports: each artifact's totals, then the biggest movers first."""

from dataclasses import dataclass
from typing import Any, ClassVar


@dataclass(frozen=True, slots=True)
class Delta:
    now: dict[str, Any]
    then: dict[str, Any]

    MOVERS: ClassVar[int] = 20
    # The grains a mover is named at, coarsest first. A function under a report's `listed` bytes
    # is absent from its list, so it counts as nothing there.
    GRAINS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("crates", "crate"),
        ("modules", "module"),
        ("functions", "function"),
    )
    TOTALS: ClassVar[tuple[str, ...]] = ("raw", "gzip", "brotli")

    def read(self) -> dict[str, Any]:
        parts = {
            part: self.part(self.now[part], self.then[part])
            for part in ("wasm", "native")
            if self.now.get(part) and self.then.get(part)
        }
        if self.now.get("package") and self.then.get("package"):
            parts["package"] = self.package(self.now["package"], self.then["package"])
        return {
            "against": self.then.get("change", ""),
            "measured": self.then.get("measured", ""),
            "parts": parts,
        }

    def marked(self) -> dict[str, Any]:
        """Return `now` with each crate, module and function naming its bytes in `then`."""
        report = dict(self.now)
        for part in ("wasm", "native"):
            if not (self.now.get(part) and self.then.get(part)):
                continue
            data = dict(self.now[part])
            for key, _ in self.GRAINS:
                before = {row["name"]: row["size"] for row in self.then[part].get(key, [])}
                data[key] = [
                    {**row, "before": before.get(row["name"], 0)} for row in data.get(key, [])
                ]
            report[part] = data
        return report

    def part(self, now: dict[str, Any], then: dict[str, Any]) -> dict[str, Any]:
        totals = {
            kind: [then["artifact"][kind], now["artifact"][kind]]
            for kind in self.TOTALS
            if kind in now["artifact"] and kind in then["artifact"]
        }
        totals["code"] = [then["total"], now["total"]]
        movers = [
            mover
            for key, kind in self.GRAINS
            for mover in self.movers(kind, now.get(key, []), then.get(key, []))
        ]
        return {"totals": totals, "movers": self.biggest(movers)}

    def package(self, now: dict[str, Any], then: dict[str, Any]) -> dict[str, Any]:
        sized = [
            {"name": name, "size": entry["minified"]["brotli"]}
            for name, entry in now["exports"].items()
        ]
        before = [
            {"name": name, "size": entry["minified"]["brotli"]}
            for name, entry in then["exports"].items()
        ]
        return {"totals": {}, "movers": self.biggest(self.movers("export", sized, before))}

    @classmethod
    def biggest(cls, movers: list[dict[str, Any]]) -> list[dict[str, Any]]:
        ordered = sorted(
            movers,
            key=lambda mover: (-abs(mover["delta"]), mover["kind"], mover["name"]),
        )
        return ordered[: cls.MOVERS]

    @staticmethod
    def movers(
        kind: str,
        now: list[dict[str, Any]],
        then: list[dict[str, Any]],
    ) -> list[dict[str, Any]]:
        after = {row["name"]: row["size"] for row in now}
        before = {row["name"]: row["size"] for row in then}
        return [
            {
                "kind": kind,
                "name": name,
                "before": before.get(name, 0),
                "after": after.get(name, 0),
                "delta": after.get(name, 0) - before.get(name, 0),
            }
            for name in sorted(after.keys() | before.keys())
            if after.get(name, 0) != before.get(name, 0)
        ]

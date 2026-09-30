from datetime import UTC, datetime
from enum import StrEnum
from functools import cached_property
import json
import os
from pathlib import Path
import shutil
from typing import TYPE_CHECKING, Annotated, Any, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import MissingError, OutcomeError
from tool.core.table import Table
from tool.size.attribution import Attribution
from tool.size.baseline import Baseline
from tool.size.bundle import Bundles
from tool.size.entry import Entry

if TYPE_CHECKING:
    from tool.core.table import Cell


class Part(StrEnum):
    WASM = "wasm"
    JS = "js"
    NATIVE = "native"
    ALL = "all"


class Size(Command):
    name = "size"
    summary = "Attribute the shipped bytes, against the size baseline."
    panel = "Measure"
    examples = (
        ("tool size wasm", "by crate, against tools/size.json"),
        ("tool size wasm --check", "the gate: fail on growth, ratchet down"),
        ("tool size js", "what each export ships"),
        ("tool size --compare old.json", "against an earlier report"),
    )

    LIBRARIES: ClassVar[tuple[str, ...]] = (
        "dist/native/*/convex-embedded.node",
        "native/android/*/libconvex_embedded_mobile.so",
        "native/apple/ConvexEmbedded.xcframework/*/libconvex_embedded_mobile.a",
    )
    ROWS: ClassVar[int] = 25
    # Crates the crate table always lists, largest first; a smaller one shows only if it moved.
    LEADING: ClassVar[int] = 12
    # Rows of the smaller breakdowns (kinds, families, standard, modules, data).
    FEW: ClassVar[int] = 10
    SECTIONS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("kinds", "by kind"),
        ("families", "by family"),
        ("standard", "std, by the crate it serves"),
        ("modules", "by module"),
    )

    @Command.line
    def run(  # noqa: PLR0913 -- Typer reads the command line from this signature
        self,
        part: Annotated[
            Part,
            typer.Argument(metavar="PART", help="wasm, js, native, or all of them."),
        ] = Part.ALL,
        *,
        no_build: Annotated[
            bool,
            typer.Option(
                "--no-build",
                help="Profile the names build a previous run kept, and the dist artifact.",
                rich_help_panel="wasm",
            ),
        ] = False,
        check: Annotated[
            bool,
            typer.Option(
                "--check",
                help=(
                    f"Fail when one of our crates or the whole module grows over "
                    f"{Baseline.TOLERANCE:.0%} past tools/size.json, or a function of ours "
                    "crosses 16 KiB; lower the baseline to anything that shrank."
                ),
                rich_help_panel="wasm",
            ),
        ] = False,
        accept: Annotated[
            bool,
            typer.Option(
                "--accept",
                help="Record the current sizes as tools/size.json, growth included.",
                rich_help_panel="wasm",
            ),
        ] = False,
        out: Annotated[
            Path | None,
            typer.Option(
                help="Where the JSON report goes.",
                show_default="target/tool/size/report.json",
            ),
        ] = None,
        compare: Annotated[
            Path | None,
            typer.Option(
                exists=True,
                dir_okay=False,
                help="A previous JSON report to compare against.",
                show_default=False,
            ),
        ] = None,
        merge: Annotated[
            tuple[Path, Path, Path, Path] | None,
            typer.Option(
                metavar="BASE OURS THEIRS OUTPUT",
                help="Merge two baselines' changes since BASE into OUTPUT (tool stack's resolver).",
                show_default=False,
            ),
        ] = None,
    ) -> None:
        if merge:
            base, ours, theirs, output = merge
            Baseline.open(ours).merge(Baseline.open(base), Baseline.open(theirs)).write(output)
            return
        report: dict[str, Any] = {}
        if part in {Part.WASM, Part.ALL}:
            report["wasm"] = self.wasm(build=not no_build)
            if check or accept:
                self.gate(accept=accept)
            else:
                self.output.table(self.crates(Baseline.open(self.baseline), self.measure()))
        if part in {Part.JS, Part.ALL}:
            report["js"] = Bundles(self.workspace, self.shell).read()
        if part in {Part.NATIVE, Part.ALL}:
            report["native"] = self.native()
        out = out or self.workspace.scratch / "size/report.json"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, indent=2) + "\n")
        previous = json.loads(compare.read_text()) if compare else None
        for table in self.tables(report, previous):
            self.output.result()
            self.output.table(table)
        self.output.result(f"\nreport: {out}")

    @property
    def names(self) -> Path:
        return self.workspace.scratch / "size/names.wasm"

    @property
    def baseline(self) -> Path:
        return self.workspace.root / "tools/size.json"

    @cached_property
    def ours(self) -> frozenset[str]:
        """Return the workspace's crates, by package and library name, as symbols name them."""
        metadata = json.loads(
            self.shell.read("cargo", "metadata", "--format-version", "1", "--no-deps"),
        )
        return frozenset(
            name.replace("-", "_")
            for package in metadata["packages"]
            for name in (
                package["name"],
                *(target["name"] for target in package["targets"]),
            )
        )

    def measure(self) -> Baseline:
        return Baseline.measure(self.attribution.symbols(self.names), self.ours)

    def rebase(self) -> dict[str, tuple[int, int]]:
        """Record a fresh build's third-party and std bytes as the baseline, and return the moves.

        Our own crates keep their accepted bytes, so the next gate still judges them.
        """
        self.wasm(build=True)
        baseline = Baseline.open(self.baseline)
        now = self.measure()
        baseline.rebase(now).write(self.baseline)
        return baseline.moves(now)

    @cached_property
    def attribution(self) -> Attribution:
        """Attribute through twiggy, found in cargo's install directory when PATH omits it."""
        cargo = self.shell.env.get("CARGO_HOME") or str(Path.home() / ".cargo")
        path = os.pathsep.join([self.shell.env.get("PATH", ""), str(Path(cargo) / "bin")])
        shell = self.shell.with_env({"PATH": path})
        if shutil.which("twiggy", path=path) is None:
            raise MissingError(what="twiggy", fix="run `cargo install twiggy --locked`")
        return Attribution(shell, self.workspace.root)

    def wasm(self, *, build: bool) -> dict[str, Any]:
        """Profile a names build beside the shipped artifact, building it too when it is missing."""
        shipped = self.workspace.package / "dist/wasm/index.wasm"
        if build:
            builder = Build(self.workspace, self.shell, self.output)
            self.names.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(builder.wasm(names=True), self.names)
            if not shipped.exists():
                builder.wasm()
        for artifact in (self.names, shipped):
            if not artifact.exists():
                raise MissingError(what=artifact, fix="run `uv run tool size wasm` to build it")
        return self.attribution.read(self.names, shipped)

    def gate(self, *, accept: bool) -> None:
        """Hold the browser module's code to its baseline, ratcheting it down on any shrink."""
        path = self.baseline
        now = self.measure()
        if accept:
            now.write(path)
            self.output.result(f"Recorded the current sizes in {path}")
            return
        baseline = Baseline.open(path)
        self.output.table(self.crates(baseline, now))
        problems = baseline.problems(now)
        if problems:
            raise OutcomeError(problems=tuple(problems))
        lowered = baseline.ratchet(now)
        if lowered != baseline:
            lowered.write(path)
            self.output.result(f"Size gate passed; lowered the baseline in {path}")
        else:
            self.output.result("Size gate passed.")

    @classmethod
    def crates(cls, baseline: Baseline, now: Baseline) -> Table:
        """Return our largest crates and every one that moved beside its baseline, then totals.

        Our crates that neither lead nor moved collapse into one row; third-party crates and std
        are one row, judged only through the total.
        """
        rows = []
        rest = [0, 0, 0]
        ordered = sorted(
            now.crates.keys() | baseline.crates.keys(),
            key=lambda c: -now.crates.get(c, 0),
        )
        for index, crate in enumerate(ordered):
            before, after = baseline.crates.get(crate, 0), now.crates.get(crate, 0)
            if index >= cls.LEADING and before == after:
                rest = [rest[0] + 1, rest[1] + before, rest[2] + after]
                continue
            rows.append(cls.moved(crate, before, after))
        if rest[0]:
            rows.append(cls.moved(f"{rest[0]} more, unchanged", rest[1], rest[2], style="dim"))
        external = sum(baseline.external.values()), sum(now.external.values())
        rows.append(cls.moved("third-party and std", *external, style="dim"))
        rows.append(cls.moved("total", baseline.total, now.total))
        return Table(
            ("crate", "baseline", "now", "delta", "change"),
            tuple(rows),
            title=f"WASM code by crate, ours and the total (fail above +{Baseline.TOLERANCE:.0%})",
            right=frozenset({1, 2, 3, 4}),
        )

    @staticmethod
    def moved(crate: str, before: int, after: int, style: str = "label") -> tuple[Cell, ...]:
        """One crate's bytes beside its baseline, colored by how far it moved."""
        change = (after - before) / before if before else 1.0 if after else 0.0
        moved = (
            "fail"
            if change > Baseline.TOLERANCE
            else "warn"
            if change > 0
            else "ok"
            if change < 0
            else "dim"
        )
        return (
            (crate, style),
            (f"{before:,}", "dim"),
            (f"{after:,}", ""),
            (f"{after - before:+,}", moved),
            (f"{change:+.1%}", moved),
        )

    def native(self) -> list[dict[str, Any]]:
        """Return each native library's raw size; an app store or npm compresses them itself."""
        package = self.workspace.package
        return [
            {
                "path": file.relative_to(package).as_posix(),
                "raw": file.stat().st_size,
                "built": datetime.fromtimestamp(file.stat().st_mtime, UTC).isoformat(),
            }
            for pattern in self.LIBRARIES
            for file in sorted(package.glob(pattern))
        ]

    @classmethod
    def tables(cls, report: dict[str, Any], previous: dict[str, Any] | None) -> list[Table]:
        """Return the report as tables: the module, its breakdowns, the exports, the libraries."""
        tables: list[Table] = []
        if wasm := report.get("wasm"):
            then = (previous or {}).get("wasm")
            tables.append(
                cls.shipped(wasm["artifact"]["shipped"], then and then["artifact"]["shipped"]),
            )
            tables += [
                cls.rows(f"WASM {title} (raw bytes)", wasm[key][: cls.FEW])
                for key, title in cls.SECTIONS
            ]
            data = wasm["data"]
            caption = (
                f"{data['bytes']:,} bytes: text {data['text']:,}, zero {data['zero']:,}, "
                f"other {data['binary']:,}; text by the crate whose literal it matches"
            )
            tables.append(
                cls.rows("WASM data section", data["crates"][: cls.FEW], caption=caption),
            )
            tables.append(cls.rows("largest functions", wasm["functions"][: cls.ROWS]))
        if js := report.get("js"):
            tables.append(cls.exports(js))
        if native := report.get("native"):
            human = Entry.human
            tables.append(
                Table(
                    ("library", "raw", "built"),
                    tuple(
                        (
                            (row["path"], "label"),
                            (human(row["raw"]), ""),
                            (row["built"][:19], "dim"),
                        )
                        for row in native
                    ),
                    title="Native and mobile libraries",
                    right=frozenset({1}),
                    wide=0,
                ),
            )
        return tables

    @staticmethod
    def shipped(shipped: dict[str, int], before: dict[str, int] | None) -> Table:
        human = Entry.human
        rows = tuple(
            (
                (kind, "label"),
                (human(shipped[kind]), "bold"),
                *(() if before is None else ((Entry.delta(shipped[kind], before[kind]), "dim"),)),
            )
            for kind in ("raw", "gzip", "brotli")
        )
        return Table(
            ("", "shipped", *(() if before is None else ("change",))),
            rows,
            title="Browser WASM",
            right=frozenset({1, 2}),
        )

    @staticmethod
    def rows(title: str, rows: list[dict[str, Any]], caption: str = "") -> Table:
        counted = any("count" in row for row in rows)
        return Table(
            ("bytes", *(("items",) if counted else ()), "name"),
            tuple(
                (
                    (f"{row['size']:,}", ""),
                    *(((f"{row['count']:,}", "dim"),) if counted else ()),
                    (row["name"], "label" if not counted else ""),
                )
                for row in rows
            ),
            title=title,
            caption=caption,
            right=frozenset({0, 1} if counted else {0}),
            wide=2 if counted else 1,
        )

    @staticmethod
    def exports(js: dict[str, Any]) -> Table:
        human = Entry.human
        rows = tuple(
            (
                (name, "label"),
                (human(entry["minified"]["raw"]), ""),
                (human(entry["minified"]["gzip"]), "dim"),
                (human(entry["minified"]["brotli"]), "bold"),
                (human(entry["dist"]["raw"]), "dim"),
                (", ".join(entry["externals"]) or "-", "dim"),
            )
            for name, entry in sorted(js.items(), key=lambda item: -item[1]["minified"]["raw"])
        )
        return Table(
            ("export", "raw", "gzip", "brotli", "dist closure", "externals"),
            rows,
            title="JavaScript by export (minified, bare imports external)",
            right=frozenset({1, 2, 3, 4}),
            wide=5,
        )

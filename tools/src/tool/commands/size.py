from datetime import UTC, datetime
from enum import StrEnum
import json
import os
from pathlib import Path
import shutil
from typing import TYPE_CHECKING, Annotated, Any, ClassVar

import typer

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import MissingError
from tool.core.table import Table
from tool.size.attribution import Attribution
from tool.size.bundle import Bundles
from tool.size.delta import Delta
from tool.size.entry import Entry
from tool.size.native import Native
from tool.size.record import Record
from tool.size.report import Sizes

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.table import Cell


class Part(StrEnum):
    WASM = "wasm"
    PACKAGE = "package"
    NATIVE = "native"
    ALL = "all"


class Size(Command):
    """`tool size`: where the shipped bytes go, and what moved since main's last report.

    A report, never a gate: nothing here fails on growth. It writes `target/tool/size/report.json`
    and, taken over main's tree, records it as the report every later one compares against.
    """

    name = "size"
    summary = "Break the shipped bytes down by crate, module and function."
    panel = "Measure"
    examples = (
        ("tool size", "every artifact, against main's report"),
        ("tool size wasm", "the browser module, by twiggy"),
        ("tool size native", "the Node addon, by nm"),
        ("tool size package", "each export, and what the package ships"),
        ("tool size --compare a.json", "against another report"),
    )

    LIBRARIES: ClassVar[tuple[str, ...]] = (
        "native/android/*/libconvex_embedded_mobile.so",
        "native/apple/ConvexEmbedded.xcframework/*/libconvex_embedded_mobile.a",
    )
    ADDON: ClassVar[str] = "dist/native/*/convex-embedded.node"
    # Rows of each table on the command line; the TUI's Size screen holds every row.
    ROWS: ClassVar[int] = 12
    FEW: ClassVar[int] = 8
    PARTS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("wasm", "Browser WASM"),
        ("native", "Node addon"),
    )

    @Command.line
    def run(
        self,
        part: Annotated[
            Part,
            typer.Argument(metavar="PART", help="wasm, package, native, or all of them."),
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
                help="A previous report to compare against, in place of main's last one.",
                show_default=False,
            ),
        ] = None,
    ) -> None:
        report: dict[str, Any] = {
            "change": self.shell.read(
                "jj",
                "log",
                "--no-graph",
                "-r",
                "@",
                "-T",
                "change_id.short(8)",
            ).strip(),
            "main": self.at_main,
            "measured": datetime.now(UTC).isoformat(timespec="seconds"),
        }
        if part in {Part.WASM, Part.ALL}:
            report["wasm"] = self.wasm(build=not no_build)
        if part in {Part.PACKAGE, Part.ALL}:
            report["package"] = {
                "exports": Bundles(self.workspace, self.shell).read(),
                "payload": Sizes(self.workspace, self.shell).payload(),
            }
        if part in {Part.NATIVE, Part.ALL}:
            report["native"] = self.native()
        record = Record.open(self.shell)
        then = json.loads(compare.read_text()) if compare else record.report
        if then is not None:
            report = Delta(report, then).marked() | {"delta": Delta(report, then).read()}
        out = out or self.workspace.scratch / "size/report.json"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, indent=2) + "\n")
        for table in self.tables(report):
            self.output.result()
            self.output.table(table)
        self.output.result()
        if report["main"] and part == Part.ALL:
            record.keep(report)
            self.output.result(f"recorded as main's report in {record.directory}")
        elif then is None:
            self.output.result(
                "no report of main to compare against: run `uv run tool size` in a checkout "
                "of main",
            )
        self.output.result(f"report: {out}")

    @property
    def at_main(self) -> bool:
        """Whether this checkout holds main's tree exactly, so its report is main's."""
        changed = self.shell.read("jj", "diff", "--name-only", "--from", "main", "--to", "@")
        return not changed.strip()

    @property
    def names(self) -> Path:
        return self.workspace.scratch / "size/names.wasm"

    def profiler(self, program: str, fix: str) -> Shell:
        """Return a shell that finds `program` in cargo's install directory when PATH omits it."""
        cargo = self.shell.env.get("CARGO_HOME") or str(Path.home() / ".cargo")
        path = os.pathsep.join([self.shell.env.get("PATH", ""), str(Path(cargo) / "bin")])
        if shutil.which(program, path=path) is None:
            raise MissingError(what=program, fix=fix)
        return self.shell.with_env({"PATH": path})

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
        shell = self.profiler("twiggy", "run `uv run tool setup --profilers`")
        return Attribution(shell, self.workspace.root).read(self.names, shipped)

    def native(self) -> dict[str, Any]:
        """Attribute the addon's code, beside the addon and mobile libraries `dist` holds."""
        package = self.workspace.package
        shell = self.profiler("nm", "install the Xcode command line tools or binutils")
        report = Native(self.workspace, shell).read()
        addon = sorted(package.glob(self.ADDON))
        artifact = Attribution.entry(addon[0]) if addon else {"raw": report["file"]}
        libraries = [
            {
                "path": file.relative_to(package).as_posix(),
                "raw": file.stat().st_size,
                "built": datetime.fromtimestamp(file.stat().st_mtime, UTC).isoformat(),
            }
            for pattern in self.LIBRARIES
            for file in sorted(package.glob(pattern))
        ]
        return {**report, "artifact": artifact, "libraries": libraries}

    @classmethod
    def tables(cls, report: dict[str, Any]) -> list[Table]:
        delta = report.get("delta", {})
        parts = delta.get("parts", {})
        since = f"since main {delta['against']}" if delta.get("against") else ""
        tables: list[Table] = []
        for part, title in cls.PARTS:
            if data := report.get(part):
                moved = parts.get(part, {})
                tables.append(cls.artifact(title, data, moved.get("totals", {}), since))
                tables += cls.breakdown(title, data)
                if moved.get("movers"):
                    tables.append(cls.movers(f"{title}: biggest movers {since}", moved["movers"]))
        if package := report.get("package"):
            tables.append(cls.exports(package["exports"]))
            if payload := package.get("payload"):
                tables.append(cls.payload(payload))
            if movers := parts.get("package", {}).get("movers"):
                tables.append(cls.movers(f"Exports, brotli: biggest movers {since}", movers))
        return tables

    @classmethod
    def artifact(
        cls,
        title: str,
        data: dict[str, Any],
        totals: dict[str, list[int]],
        since: str,
    ) -> Table:
        sizes = {**data["artifact"], "code": data["total"]}
        rows = tuple(
            (
                (kind, "label"),
                (Entry.human(sizes[kind]), "bold"),
                cls.change(*totals[kind]) if kind in totals else ("", "dim"),
            )
            for kind in ("raw", "gzip", "brotli", "code")
            if kind in sizes
        )
        return Table(
            ("", "bytes", since),
            rows,
            title=title,
            caption=f"code: {data['count']:,} functions, attributed by {data['tool']}",
            right=frozenset({1, 2}),
        )

    @classmethod
    def breakdown(cls, title: str, data: dict[str, Any]) -> list[Table]:
        total = max(data["total"], 1)
        groups = data["monomorphs"][: cls.FEW]
        return [
            cls.rows(f"{title} by crate", data["crates"][: cls.ROWS], total),
            cls.rows(f"{title} by module", data["modules"][: cls.ROWS], total),
            cls.rows(f"{title}: largest functions", data["functions"][: cls.ROWS], total),
            Table(
                ("bytes", "copies", "largest", "generic body"),
                tuple(
                    (
                        (f"{group['size']:,}", ""),
                        (f"{group['count']:,}", "dim"),
                        (f"{group['largest']:,}", "dim"),
                        (group["name"], "label"),
                    )
                    for group in groups
                ),
                title=f"{title}: generic bodies compiled many times",
                right=frozenset({0, 1, 2}),
                wide=3,
            ),
        ]

    @staticmethod
    def rows(title: str, rows: list[dict[str, Any]], total: int) -> Table:
        return Table(
            ("bytes", "share", "name"),
            tuple(
                (
                    (f"{row['size']:,}", ""),
                    (f"{row['size'] / total:.1%}", "dim"),
                    (row["name"], "label"),
                )
                for row in rows
            ),
            title=title,
            right=frozenset({0, 1}),
            wide=2,
        )

    @classmethod
    def movers(cls, title: str, movers: list[dict[str, Any]]) -> Table:
        return Table(
            ("delta", "before", "after", "kind", "name"),
            tuple(
                (
                    cls.change(mover["before"], mover["after"]),
                    (f"{mover['before']:,}", "dim"),
                    (f"{mover['after']:,}", ""),
                    (mover["kind"], "dim"),
                    (mover["name"], "label"),
                )
                for mover in movers[: cls.ROWS]
            ),
            title=title,
            right=frozenset({0, 1, 2}),
            wide=4,
        )

    @staticmethod
    def change(before: int, after: int) -> Cell:
        """Return a move in bytes, coloured by its direction; growth is never a failure."""
        moved = after - before
        style = "warn" if moved > 0 else "ok" if moved < 0 else "dim"
        return (f"{moved:+,}", style)

    @staticmethod
    def payload(payload: dict[str, Any]) -> Table:
        human = Entry.human
        return Table(
            ("shipped", "raw", "gzip", "brotli"),
            tuple(
                (
                    (name, "label"),
                    (human(entry["raw"]), ""),
                    (human(entry["gzip"]), "dim"),
                    (human(entry["brotli"]), "bold"),
                )
                for name, entry in payload.items()
            ),
            title="Package payload, by kind and profile",
            right=frozenset({1, 2, 3}),
        )

    @staticmethod
    def exports(exports: dict[str, Any]) -> Table:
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
            for name, entry in sorted(exports.items(), key=lambda item: -item[1]["minified"]["raw"])
        )
        return Table(
            ("export", "raw", "gzip", "brotli", "dist closure", "externals"),
            rows,
            title="JavaScript by export (minified, bare imports external)",
            right=frozenset({1, 2, 3, 4}),
            wide=5,
        )

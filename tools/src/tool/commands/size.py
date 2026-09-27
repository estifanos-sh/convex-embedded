from datetime import UTC, datetime
from enum import StrEnum
import json
import os
from pathlib import Path
import shutil
from typing import TYPE_CHECKING, Any, ClassVar, override

from tool.commands.build import Build
from tool.core.command import Command
from tool.core.error import MissingError, OutcomeError
from tool.core.table import Table
from tool.size.attribution import Attribution
from tool.size.baseline import Baseline
from tool.size.bundle import Bundles
from tool.size.entry import Entry

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Part(StrEnum):
    WASM = "wasm"
    JS = "js"
    NATIVE = "native"
    ALL = "all"


class Size(Command):
    name = "size"
    summary = (
        "Attribute the shipped bytes: the browser WASM by crate, module and function (a names "
        "build profiled by twiggy), the JavaScript each export puts in an application, and the "
        "native and mobile libraries."
    )

    LIBRARIES: ClassVar[tuple[str, ...]] = (
        "dist/native/*/convex-embedded.node",
        "native/android/*/libconvex_embedded_mobile.so",
        "native/apple/ConvexEmbedded.xcframework/*/libconvex_embedded_mobile.a",
    )
    ROWS: ClassVar[int] = 25

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("part", nargs="?", default=Part.ALL, type=Part, choices=list(Part))
        parser.add_argument(
            "--no-build",
            action="store_true",
            help="wasm: profile the names build a previous run kept, and the dist artifact",
        )
        parser.add_argument(
            "--check",
            action="store_true",
            help=(
                "wasm: fail when a crate grows over 2%% past tools/size.json or a function crosses "
                "16 KiB; ratchet the baseline down to anything that shrank"
            ),
        )
        parser.add_argument(
            "--accept",
            action="store_true",
            help="wasm: record the current sizes as tools/size.json, growth included",
        )
        parser.add_argument("--out", type=Path, help="where the JSON report goes")
        parser.add_argument("--compare", type=Path, help="a previous JSON report")
        parser.add_argument(
            "--merge",
            nargs=4,
            type=Path,
            metavar=("BASE", "OURS", "THEIRS", "OUTPUT"),
            help="merge two baselines' changes since BASE into OUTPUT (tool stack's resolver)",
        )

    @property
    def names(self) -> Path:
        return self.workspace.scratch / "size/names.wasm"

    @property
    def attribution(self) -> Attribution:
        """Attribute through twiggy, found in cargo's install directory when PATH omits it."""
        cargo = self.shell.env.get("CARGO_HOME") or str(Path.home() / ".cargo")
        path = os.pathsep.join([self.shell.env.get("PATH", ""), str(Path(cargo) / "bin")])
        shell = self.shell.with_env({"PATH": path})
        if shutil.which("twiggy", path=path) is None:
            raise MissingError(what="twiggy", fix="run `cargo install twiggy --locked`")
        return Attribution(shell, self.workspace.root)

    @override
    def run(self, args: Namespace) -> None:
        if args.merge:
            base, ours, theirs, output = args.merge
            Baseline.open(ours).merge(Baseline.open(base), Baseline.open(theirs)).write(output)
            return
        report: dict[str, Any] = {}
        if args.part in {Part.WASM, Part.ALL}:
            report["wasm"] = self.wasm(build=not args.no_build)
            if args.check or args.accept:
                self.gate(accept=args.accept)
        if args.part in {Part.JS, Part.ALL}:
            report["js"] = Bundles(self.workspace, self.shell).read()
        if args.part in {Part.NATIVE, Part.ALL}:
            report["native"] = self.native()
        out = args.out or self.workspace.scratch / "size/report.json"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps(report, indent=2) + "\n")
        previous = json.loads(args.compare.read_text()) if args.compare else None
        self.output.result(self.render(report, previous))
        self.output.result(f"\nReport: {out}")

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
        path = self.workspace.root / "tools/size.json"
        now = Baseline.measure(self.attribution.symbols(self.names))
        if accept:
            now.write(path)
            self.output.result(f"Recorded the current sizes in {path}")
            return
        baseline = Baseline.open(path)
        self.output.table(self.crates(baseline, now), result=False)
        problems = baseline.problems(now)
        if problems:
            raise OutcomeError(problems=tuple(problems))
        lowered = baseline.ratchet(now)
        if lowered != baseline:
            lowered.write(path)
            self.output.result(f"Size gate passed; lowered the baseline in {path}")
        else:
            self.output.result("Size gate passed.")

    @staticmethod
    def crates(baseline: Baseline, now: Baseline) -> Table:
        """Return each crate's bytes beside its baseline, colored by how far it moved."""
        rows = []
        for crate in sorted(
            now.crates.keys() | baseline.crates.keys(),
            key=lambda c: -now.crates.get(c, 0),
        ):
            before, after = baseline.crates.get(crate, 0), now.crates.get(crate, 0)
            change = (after - before) / before if before else 1.0 if after else 0.0
            style = (
                "fail"
                if change > Baseline.TOLERANCE
                else "warn"
                if change > 0
                else "ok"
                if change < 0
                else "dim"
            )
            rows.append(
                (
                    (crate, "label"),
                    (f"{before:,}", "dim"),
                    (f"{after:,}", ""),
                    (f"{after - before:+,}", style),
                    (f"{change:+.1%}", style),
                ),
            )
        return Table(
            ("crate", "baseline", "now", "delta", "change"),
            tuple(rows),
            title=f"WASM code by crate (fails above +{Baseline.TOLERANCE:.0%})",
            right=frozenset({1, 2, 3, 4}),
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
    def render(cls, report: dict[str, Any], previous: dict[str, Any] | None) -> str:
        human = Entry.human
        lines: list[str] = []
        if wasm := report.get("wasm"):
            shipped = wasm["artifact"]["shipped"]
            lines += [
                "Browser WASM",
                (
                    f"  shipped: raw {human(shipped['raw'])}, gzip {human(shipped['gzip'])}, "
                    f"brotli {human(shipped['brotli'])}"
                ),
            ]
            if previous and (then := previous.get("wasm")):
                before = then["artifact"]["shipped"]
                lines.append(
                    "  change: "
                    + ", ".join(
                        f"{kind} {Entry.delta(shipped[kind], before[kind])}"
                        for kind in ("raw", "gzip", "brotli")
                    ),
                )
            for table in ("kinds", "families", "crates", "standard", "modules"):
                lines += ["", f"  by {table} (raw bytes, items)"]
                lines += [
                    f"    {row['size']:>9}  {row['count']:>5}  {row['name']}"
                    for row in wasm[table][: cls.ROWS]
                ]
            data = wasm["data"]
            lines += [
                "",
                (
                    f"  data section: {data['bytes']} bytes; text {data['text']}, "
                    f"zero {data['zero']}, other {data['binary']}; "
                    "text by the crate whose literal it matches"
                ),
            ]
            lines += [
                f"    {row['size']:>9}  {row['name']}" for row in data["crates"][: cls.ROWS // 2]
            ]
            lines += ["", "  largest functions"]
            lines += [
                f"    {row['size']:>9}  {row['name'][:140]}"
                for row in wasm["functions"][: cls.ROWS]
            ]
        if js := report.get("js"):
            lines += ["", "JavaScript by export (minified bundle, every bare import external)"]
            for name, entry in sorted(js.items(), key=lambda item: -item[1]["minified"]["raw"]):
                minified = entry["minified"]
                lines.append(
                    f"  {name}: raw {human(minified['raw'])}, gzip {human(minified['gzip'])}, "
                    f"brotli {human(minified['brotli'])}; "
                    f"dist closure {human(entry['dist']['raw'])}"
                    f"; externals {', '.join(entry['externals']) or '-'}",
                )
                lines += [
                    f"      {human(output['raw'])} ({human(output['brotli'])} br)  {output['path']}"
                    for output in entry["outputs"]
                    if len(entry["outputs"]) > 1
                ]
                lines += [
                    f"      {human(row['raw'])}  {row['name']}"
                    for row in entry["sources"]["packages"][:6]
                    if row["name"] != "<package>"
                ]
        if native := report.get("native"):
            lines += ["", "Native and mobile libraries"]
            lines += [
                f"  {row['path']}: {human(row['raw'])} (built {row['built']})" for row in native
            ]
        return "\n".join(lines)

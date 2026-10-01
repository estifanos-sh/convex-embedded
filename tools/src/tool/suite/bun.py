import os
from pathlib import Path
import re
import shutil
from typing import TYPE_CHECKING

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.dist import Dist
from tool.core.error import MissingError
from tool.core.outcome import Outcome
from tool.core.shell import Shell
from tool.core.tally import Tally

if TYPE_CHECKING:
    from tool.core.workspace import Workspace


class Bun:
    """`bun test`, then a `bun build --compile` binary that must run with no addon on disk."""

    ANSI = re.compile(r"\x1b\[[0-9;]*m")
    MEBIBYTE = 1048576

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def run(self) -> Outcome:
        target = re.sub(r"-musl$", "-gnu", Build.target())
        addon = self.workspace.package / "dist/native" / target / "convex-embedded.node"
        if shutil.which("bun") is None:
            raise MissingError(
                what="`bun` on PATH for the Bun lane",
                fix="install it from https://bun.sh",
            )
        if not addon.exists():
            raise MissingError(
                what=f"{addon} for the Bun lane",
                fix="run `uv run tool build native` first",
            )
        with (
            Dist.open(self.workspace).read(self.shell, "bun") as held,
            Budget.open(held.env).acquire(held, "bun") as reading,
        ):
            self.shell = reading
            tally, problem = self.test()
            if problem is not None:
                return Outcome(tally, (problem,))
            problem = self.compiled()
        return Outcome(tally, () if problem is None else (problem,))

    def test(self) -> tuple[Tally, str | None]:
        """Run `bun test`; return its tally and why it failed, if it did."""
        run = self.shell.capture("bun", "test", "./tests/bun/client.ts", cwd=self.workspace.package)
        # `bun test` writes its report to stderr, so both streams are read.
        output = run.stdout + run.stderr
        self.shell.say(output)
        output = self.ANSI.sub("", output)
        passed = self.count(output, "pass")
        failed = self.count(output, "fail")
        tally = Tally(passed + failed, failed)
        if run.returncode != 0 or failed > 0:
            return tally, f"The Bun lane exited {run.returncode} with {failed} failing tests."
        if passed == 0:
            return tally, "The Bun lane executed no tests."
        return tally, None

    @staticmethod
    def count(output: str, status: str) -> int:
        found = re.search(rf"^\s*(\d+) {status}$", output, re.MULTILINE)
        return int(found.group(1)) if found else 0

    def compiled(self) -> str | None:
        """Return why the compiled binary failed to run with no addon on disk, or `None`."""
        # `bun build --compile` embeds an addon only for a literal `require` specifier; running the
        # binary from an otherwise empty directory is what tells an embedded addon from a found one.
        with self.workspace.temporary("convex-embedded-bun-compile-") as scratch:
            work = Path(scratch)
            binary = work / "convex-embedded"
            self.shell.run(
                "bun",
                "build",
                "--compile",
                self.workspace.package / "tests/bun/cli.ts",
                "--outfile",
                binary,
                cwd=work,
            )
            bare = Shell(
                work,
                {
                    "CONVEX_EMBEDDED_DB": str(work / "db.sqlite3"),
                    "PATH": "/usr/bin:/bin",
                    **({"NODE_ENV": os.environ["NODE_ENV"]} if "NODE_ENV" in os.environ else {}),
                },
            )
            bare.read(binary, "send", "compiled")
            listed = bare.read(binary, "list")
            if listed.strip() != "compiled":
                return f"The compiled Bun binary listed {listed!r}."
            size = binary.stat().st_size / self.MEBIBYTE
            self.shell.say(
                f"Compiled single-file binary: {size:.1f} MB, ran with no addon on disk.",
            )
        return None

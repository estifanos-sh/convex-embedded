import contextlib
import json
from pathlib import Path
import shutil
from typing import Annotated

import typer

from tool.commands.lane import Lane
from tool.commands.stack import Stack
from tool.core.command import Command
from tool.core.deployments import Deployments
from tool.core.error import FailureError, RefusalError
from tool.size.attribution import Attribution
from tool.size.record import Record


class Land(Command):
    """`tool land`: stack lanes onto main, validate what they can break, and move main."""

    name = "land"
    summary = "Land lanes: stack, validate what they affect, move main."
    panel = "Integrate"
    examples = (
        ("tool land toolux", "one lane, validated by what it touches"),
        ("tool land a b c", "three lanes; disjoint ones validate as one"),
        ("tool land fix --full", "every validate step first"),
    )

    @Command.line
    def run(
        self,
        lanes: Annotated[
            list[str],
            typer.Argument(
                metavar="LANE...",
                help="In landing order: a lane (its `rift/<lane>` bookmark) or a revision.",
            ),
        ],
        *,
        full: Annotated[
            bool,
            typer.Option("--full", help="Run every validate step, not only what the diff affects."),
        ] = False,
    ) -> None:
        """Land each batch in turn; a batch that fails leaves main where it was."""
        self.refuse()
        batches = self.batches(lanes)
        sizes = []
        for number, batch in enumerate(batches, 1):
            if len(batches) > 1:
                self.output.progress(f"batch {number} of {len(batches)}: {' '.join(batch)}")
            if self.land(batch, full=full) and (line := self.size()):
                sizes.append(line)
        for line in sizes:
            self.output.result(line)
        self.output.result(f"landed {' '.join(lanes)}; main is {self.one('main', 'change_id')}")

    def refuse(self) -> None:
        """Land only from the integration checkout, and never over work in its working copy."""
        copies = self.one("@", "working_copies")
        if "default@" not in copies.split():
            raise RefusalError(
                action="land from this workspace",
                reason=f"it is {copies or 'not a workspace'}; landing moves the integration "
                "checkout's main",
                fix="run it from the `default` workspace",
            )
        if not self.one("@ & empty()", "change_id"):
            raise RefusalError(
                action="land",
                reason="the working copy holds changes",
                fix="commit them (`jj commit`) or move them aside first",
            )

    def batches(self, lanes: list[str]) -> list[list[str]]:
        """Group `lanes`, in order, into batches whose changes touch no file in common."""
        stack = Stack(self.workspace, self.shell, self.output)
        batches: list[tuple[list[str], set[str]]] = []
        for lane in lanes:
            revset = stack.revset(lane)
            touched = set(self.paths(f"heads(::main & ::({revset}))", revset))
            if batches and not batches[-1][1] & touched:
                batches[-1][0].append(lane)
                batches[-1][1].update(touched)
            else:
                batches.append(([lane], touched))
        return [batch for batch, _ in batches]

    def land(self, batch: list[str], *, full: bool) -> bool:
        """Land `batch` and return whether its validation built the browser module."""
        stack = Stack(self.workspace, self.shell, self.output)
        top = stack.stack(batch, "main")
        self.shell.run("jj", "new", "--quiet", top)
        self.shell.run("pnpm", "install", "--offline")
        # The stacked tree's own `tool` generates and validates it, never this process's: a lane
        # that changes `tools/` (a gate, the affected-steps table) is judged by its own code.
        self.shell.run("uv", "run", "tool", "generate")
        built = "wasm" in self.validate(batch, top, full=full)
        landed = "@-"
        if self.one("@ ~ empty()", "change_id"):
            landed = "@"
            self.shell.run(
                "jj",
                "describe",
                "--quiet",
                "-m",
                f"land: regenerate for {' '.join(batch)}",
            )
        self.shell.run("jj", "bookmark", "set", "--quiet", "main", "-r", landed)
        if landed == "@":
            self.shell.run("jj", "new", "--quiet", "main")
        for lane in batch:
            self.release(lane)
        # A commit the stack copied because a lane's working copy built on it is spent once that
        # workspace is gone and nothing else builds on it.
        copied = [change for change, fate, _, _ in stack.fates if fate == "copied"]
        if copied:
            spent = f"({' | '.join(copied)}) ~ ::(working_copies() | bookmarks())"
            if self.one(spent, "change_id"):
                self.shell.run("jj", "abandon", "--quiet", spent)
        return built

    def validate(self, batch: list[str], top: str, *, full: bool) -> list[str]:
        """Run the stacked tree's validate over what `batch` can break, as a child process.

        This process holds the dev lease while it runs when a step the child chose needs it; the
        child finds the lease held in its environment and never asks for it again.
        """
        chosen = ("--skip", "install", "generate") if full else ("--landing", "main")
        plan = json.loads(self.shell.read("uv", "run", "tool", "validate", *chosen, "--plan"))
        steps = [str(step) for step in plan["steps"]]
        paths = self.paths("main", "@")
        self.output.progress(
            f"{len(paths)} paths changed; validating {', '.join(steps) or 'nothing'}",
        )
        if not steps:
            return steps
        name = f"land-{'-'.join(batch)}"
        with contextlib.ExitStack() as held:
            shell = self.shell
            if plan["lease"]:
                lease = Deployments.open(shell.env).hold(shell, f"land {' '.join(batch)}")
                shell = held.enter_context(lease)
            code = shell.run("uv", "run", "tool", "validate", name, *chosen, tty=True, check=False)
        if code:
            summary = self.workspace.scratch / "validate" / name / "summary.txt"
            raise FailureError(
                what=f"landing {' '.join(batch)}",
                detail=f"validation failed (see {summary}); main stays at "
                f"{self.one('main', 'change_id')}, the stack at {top}",
            )
        return steps

    def size(self) -> str | None:
        """Measure the browser module the landing built against the one main last shipped.

        A report line, never a verdict: it reads the module the validation already built, and
        an unreadable one only leaves the line out.
        """
        record = Record(self.workspace.scratch / "size")
        try:
            now = Attribution.entry(self.workspace.package / "dist/wasm/index.wasm")
        except OSError:
            return None
        then = record.shipped
        record.ship(self.one("main", "change_id.short(8)"), now)
        return Record.moved(now, then)

    def release(self, lane: str) -> None:
        """Delete a landed lane's bookmarks, and its workspace once nothing unlanded is in it."""
        for bookmark in (f"rift/{lane}", Lane.bookmark(lane)):
            if self.one(f'present(bookmarks(exact:"{bookmark}"))', "change_id"):
                self.shell.run("jj", "bookmark", "delete", "--quiet", f"exact:{bookmark}")
        names = self.shell.read("jj", "workspace", "list", "-T", 'name ++ "\\n"').split()
        if lane not in names or lane == "default":
            return
        if self.one(f"{lane}@ ~ ::main ~ empty()", "change_id"):
            self.output.warning(f"land: {lane}@ holds work main lacks; keeping its workspace")
            return
        root = Path(self.shell.read("jj", "workspace", "root", "--name", lane).strip()).resolve()
        copy = self.one(f"{lane}@", "commit_id")
        self.shell.run("jj", "workspace", "forget", lane)
        self.shell.run(
            "jj",
            "abandon",
            "--quiet",
            f"present({copy}) & empty() ~ ::main",
            check=False,
        )
        home = Lane(self.workspace, self.shell, self.output).home.resolve()
        if root.is_relative_to(home) and root != home:
            shutil.rmtree(root, ignore_errors=True)
        else:
            self.output.warning(f"land: {root} is outside {home}; forgot {lane}, kept its files")

    def paths(self, start: str, end: str) -> list[str]:
        """Return the paths the diff from `start` to `end` touches."""
        listed = self.shell.read("jj", "diff", "--name-only", "--from", start, "--to", end)
        return listed.split()

    def one(self, revset: str, field: str) -> str:
        """Return `field` of the commits `revset` names, joined, or nothing for none."""
        return self.shell.read("jj", "log", "--no-graph", "-r", revset, "-T", field).strip()

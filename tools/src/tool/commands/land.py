import contextlib
from dataclasses import dataclass
import json
import os
from pathlib import Path
import shutil
import sys
import time
from typing import TYPE_CHECKING, Annotated

import typer

from tool.commands.lane import Lane
from tool.commands.stack import Stack
from tool.conflicts import Conflicts
from tool.core.command import Command
from tool.core.copies import Copies
from tool.core.error import ConflictError, FailureError, RefusalError
from tool.core.holder import COMMAND, Holder
from tool.core.lock import Lock
from tool.core.screen import Screen

if TYPE_CHECKING:
    from collections.abc import Iterator


@dataclass(frozen=True, slots=True)
class Batch:
    """The lanes one landing attempt took, and their fate: landed, or why they did not."""

    lanes: tuple[str, ...]
    fate: str


class Land(Command):
    """`tool land`: stack lanes onto main, validate what they can break, and move main.

    `--into <bookmark>` lands onto an integration line's bookmark exactly as onto main.
    """

    name = "land"
    # The fates of a landing's stack whose originals it accounts for: moved into main, copied
    # there, or already there.
    STACKED = frozenset({"moved", "copied", "stacked", "abandoned"})
    # When the landing's own change was made: what the integration checkout wrote since is carried
    # across an update when a lane's operation leaves it stale.
    began = 0.0
    # The bookmark the lanes land onto.
    into = "main"
    # What the integration checkout's working copy held when `began` was taken.
    summary = "Land lanes: stack, validate what they affect, move main."
    panel = "Integrate"
    examples = (
        ("tool land toolux", "one lane, validated by what it touches"),
        ("tool land a b c", "three lanes; ones that stack cleanly validate as one"),
        ("tool land engine --into rift/rebuild", "a lane onto an integration line"),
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
        into: Annotated[
            str,
            typer.Option(help="The bookmark to land onto and move, main unless named."),
        ] = "main",
    ) -> None:
        """Land each batch in turn, carrying on past a lane that cannot land, then say each fate.

        A batch that fails validation is rolled back, leaving main as it was, and its lanes are
        reported failed; a lane that conflicts with main by hand is refused for a rebase.
        """
        fates: dict[str, str] = {}
        self.into = into
        with self.hold(" ".join(lanes)):
            self.start(lanes)
            remaining = list(lanes)
            for lane in [lane for lane in remaining if self.held(lane)]:
                fates[lane] = "already landed"
                remaining.remove(lane)
            while remaining:
                try:
                    batch = self.batch(remaining)
                except ConflictError as conflict:
                    if conflict.lane not in remaining:
                        raise
                    fates[conflict.lane] = f"refused, needs a rebase onto {self.into}: {conflict}"
                    remaining.remove(conflict.lane)
                    continue
                for lane in batch.lanes:
                    fates[lane] = batch.fate
                remaining = remaining[len(batch.lanes) :]
            self.prune()
        for lane in lanes:
            self.output.result(f"{lane}: {fates[lane]}")
        self.output.result(f"{self.into} is {self.one(self.into, 'change_id')}")
        unlanded = [lane for lane in lanes if fates[lane] not in {"landed", "already landed"}]
        if unlanded:
            raise FailureError(
                what=f"landing {' '.join(unlanded)}",
                detail="; ".join(f"{lane} {fates[lane]}" for lane in unlanded),
            )

    @property
    def lock(self) -> Path:
        return self.workspace.scratch / "land.lock"

    @contextlib.contextmanager
    def hold(self, what: str) -> Iterator[None]:
        """Hold the checkout's landing lock for the whole landing; wait, naming the holder.

        Two landings in one checkout would each stack onto the main they found and move it to
        their own commit, the later dropping what the earlier landed.
        """
        lock = Lock.open(self.lock, block=False)
        if lock is None:
            with self.shell.waiting(f"land: {what} waits for {self.holder()}"):
                lock = Lock.open(self.lock)
        try:
            lock.write(
                {
                    "pid": os.getpid(),
                    "lane": what,
                    "command": self.shell.env.get(COMMAND) or " ".join(sys.argv[1:]),
                    "since": time.time(),
                },
            )
            yield
        finally:
            lock.close()

    def holder(self) -> str:
        fields = Lock.holder(self.lock)
        if fields is None:
            return "a landing that just finished"
        owners = Lock.owners(self.shell, [self.lock]).get(self.lock.name, [])
        holder = Holder.decode(fields).verified(owners)
        held = Screen.span(time.time() - holder.since) if holder.since else "?"
        return f"the landing of {holder.lane} `{holder.command}` (pid {holder.pid}, held {held})"

    def start(self, lanes: list[str]) -> None:
        """Take an empty change on main in the integration checkout, refusing over any work.

        A lane that rebased what the checkout's working copy sat on leaves it stale, so it is
        brought up to date first.
        """
        self.shell.run("jj", "workspace", "update-stale", "--quiet", check=False)
        self.refuse(lanes)
        held = self.paths("@-", "@")
        if held:
            raise RefusalError(
                action="land",
                reason=f"the working copy holds changes to {' '.join(held)}",
                fix="commit them (`jj commit`) or move them aside first",
            )
        if self.one("@-", "commit_id") != self.one(self.into, "commit_id"):
            self.shell.run("jj", "new", "--quiet", self.into)

    def refuse(self, lanes: list[str]) -> None:
        """Land onto main only from the integration checkout, and onto a line from any but a lane's.

        A line has no checkout of its own to keep; a landed lane's workspace is forgotten, so the
        landing cannot run in it.
        """
        if not self.one(f'present(bookmarks(exact:"{self.into}"))', "change_id"):
            raise RefusalError(
                action=f"land into {self.into}",
                reason="it names no bookmark",
                fix="name the bookmark of the line to land onto",
            )
        copies = self.one("@", "working_copies")
        if self.into != "main":
            ours = {f"{lane}@" for lane in lanes} & set(copies.split())
            if ours:
                raise RefusalError(
                    action="land from this workspace",
                    reason=f"it is {' '.join(sorted(ours))}, a lane this landing releases",
                    fix="run it from a workspace that is not one of the lanes",
                )
            return
        if "default@" not in copies.split():
            raise RefusalError(
                action="land from this workspace",
                reason=f"it is {copies or 'not a workspace'}; landing moves the integration "
                "checkout's main",
                fix="run it from the `default` workspace",
            )

    def held(self, lane: str) -> bool:
        """Whether main already holds `lane`, as a landing leaves a lane it landed.

        Its bookmark is gone, and its working copy is empty on a commit main holds, or main's own.
        """
        stack = Stack(self.workspace, self.shell, self.output)
        if stack.listed(f'bookmarks(exact:"rift/{lane}")'):
            return False
        workspaces = self.shell.read("jj", "workspace", "list", "-T", 'name ++ "\\n"').split()
        return lane in workspaces and bool(
            stack.listed(f"{lane}@ & empty() & (::{self.into})+")
            or stack.listed(f"{lane}@ & ::{self.into}"),
        )

    def batch(self, lanes: list[str]) -> Batch:
        """Land the longest prefix of `lanes` that stacks onto main with no hand-written conflict.

        Lanes that edit the same files in compatible ways land together; a lane that conflicts
        with one before it starts the next batch, and one that conflicts with main is refused.
        """
        try:
            return self.tried(tuple(lanes))
        except ConflictError as conflict:
            if conflict.lane not in lanes[1:]:
                raise
            ahead = lanes[: lanes.index(conflict.lane)]
            self.output.progress(
                f"{conflict.lane} conflicts with {' '.join(ahead)}; landing those first",
            )
            return self.tried(tuple(ahead))

    def tried(self, lanes: tuple[str, ...]) -> Batch:
        """Attempt `lanes` as one batch; a failed generate or validate leaves it unlanded.

        The batch landed exactly when the bookmark moved: a failure after the move, releasing the
        lanes, is reported beside it and never as a landing that did not happen.
        """
        base = self.one(self.into, "commit_id")
        try:
            self.attempt(list(lanes))
        except FailureError as failure:
            if self.one(self.into, "commit_id") == base:
                self.output.warning(f"land: {' '.join(lanes)} did not land: {failure}")
                return Batch(lanes, f"did not land: {failure}")
            self.output.warning(f"land: {' '.join(lanes)} landed, then: {failure}")
        return Batch(lanes, "landed")

    def attempt(self, batch: list[str]) -> None:
        """Land `batch`, or roll the repository back to where it started, whatever stopped it.

        Every jj operation the landing runs, its children's included, is recorded under a user
        name of its own, so a rollback can tell them from a lane's working at the same time.
        """
        # Every other workspace is snapshotted before anything is rewritten, and each one the
        # landing (or its rollback) leaves stale is updated with its edits kept.
        self.began = time.time()
        copies = Copies(self.shell, self.output, self.into)
        marks = copies.record()
        try:
            start = self.shell.read(
                "jj",
                "--ignore-working-copy",
                "op",
                "log",
                "--no-graph",
                "-n",
                "1",
                "-T",
                "id",
            ).strip()
            marker = f"land.{start[:12]}"
            shell = self.shell
            self.shell = shell.with_env({"JJ_OP_USERNAME": marker})
            try:
                stack = self.land(batch)
            except BaseException:
                self.rollback(start, marker)
                raise
            finally:
                self.shell = shell
            self.settle(batch, stack)
        finally:
            copies.refresh(marks)

    def rollback(self, start: str, marker: str) -> None:
        """Undo every operation the landing ran since `start`, and nothing a lane ran.

        Each of the landing's own operations is reverted, newest first, never the repository
        restored to `start`: a lane's operation may land at any moment, between reading the log
        and undoing it too, and a restore would undo it with the landing's.
        """
        self.fresh()
        listed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "op",
            "log",
            "--no-graph",
            "-T",
            'id ++ " " ++ user ++ "\\n"',
        )
        ours: list[str] = []
        for line in listed.splitlines():
            operation, user = line.split(" ", 1)
            if operation == start:
                break
            if user.startswith(f"{marker}@"):
                ours.append(operation)
        try:
            for operation in ours:
                self.shell.run("jj", "op", "revert", "--quiet", operation)
        except Exception:
            self.output.warning(f"land: the rollback failed; revert its operations since {start}")
            raise
        self.output.warning(
            f"land: reverted its {len(ours)} operations since {start[:12]}; {self.into} stays at "
            f"{self.one(self.into, 'change_id')}",
        )

    def land(self, batch: list[str]) -> Stack:
        """Stack, validate and move main to `batch`."""
        stack = Stack(self.workspace, self.shell, self.output)
        base = self.one(self.into, "commit_id")
        own = self.touched([stack.revset(lane) for lane in batch], base)
        top = stack.stack(batch, self.into)
        self.confined(own, base, top)
        self.shell.run("jj", "new", "--quiet", top)
        self.began = time.time()
        self.shell.run("pnpm", "install", "--offline")
        # The stacked tree's own `tool` generates and validates it, never this process's: a lane
        # that changes `tools/` (a gate, the affected-steps table) is judged by its own code.
        self.shell.run("uv", "run", "tool", "generate")
        self.validate(batch)
        self.fresh()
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
        self.claim(base)
        self.shell.run("jj", "bookmark", "set", "--quiet", self.into, "-r", landed)
        if landed == "@":
            self.shell.run("jj", "new", "--quiet", self.into)
        return stack

    def touched(self, revisions: list[str], base: str) -> set[str]:
        """Return the paths the lanes' own commits change, each against its own parents.

        A rename changes both its source and its target, so both are the lane's own.
        """
        moved = " | ".join(f"(({base})..({revision}))" for revision in revisions)
        listed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            moved,
            "-T",
            'self.diff().files().map(|entry| entry.source().path().display() ++ "\\n" ++ '
            'entry.target().path().display() ++ "\\n").join("")',
        )
        return set(listed.split())

    def confined(self, own: set[str], base: str, top: str) -> None:
        """Refuse a stack whose diff onto `base` touches a path no lane commit of it changed.

        Stacking replays the lanes' own diffs, and resolution regenerates generated files alone:
        any other path the stack moves is a tree the lanes never wrote, which would delete or
        revert main's work.
        """
        foreign = sorted(
            path
            for path in self.paths(base, top)
            if path not in own and not Conflicts.generated(path)
        )
        if foreign:
            raise RefusalError(
                action="land the stack",
                reason=f"its diff touches paths no lane commit changed: {', '.join(foreign)}",
                fix=f"rebase the lane onto {self.into} in its own workspace, then land again",
            )

    def claim(self, base: str) -> None:
        """Refuse to move main unless it is still `base`, the commit the batch was stacked onto.

        Moving a main that moved meanwhile would drop whatever moved it.
        """
        now = self.one(self.into, "commit_id")
        if now != base:
            raise RefusalError(
                action=f"move {self.into}",
                reason=f"{self.into} moved from {base[:12]} to {now[:12]} while the landing ran",
                fix=f"land again: it stacks onto {self.into} as it is now",
            )

    def settle(self, batch: list[str], stack: Stack) -> None:
        """Release the landed lanes and the copies the stack no longer needs."""
        self.fresh()
        stacked = {change for change, fate, _, _ in stack.fates if fate in Land.STACKED}
        for lane in batch:
            self.release(lane, stacked)
        # A commit the stack copied because a lane's working copy built on it is spent once that
        # workspace is gone and nothing else builds on it.
        copied = [change for change, fate, _, _ in stack.fates if fate == "copied"]
        if copied:
            # The stack may have abandoned an original it copied, which then names no revision.
            spent = (
                f"({' | '.join(f'present({change})' for change in copied)})"
                " ~ ::(working_copies() | bookmarks())"
            )
            if self.one(spent, "change_id"):
                self.shell.run("jj", "abandon", "--quiet", spent)

    def validate(self, batch: list[str]) -> None:
        """Run the stacked tree's validate over what `batch` can break, as a child process."""
        chosen = ("--landing", self.into)
        plan = json.loads(self.shell.read("uv", "run", "tool", "validate", *chosen, "--plan"))
        steps = [str(step) for step in plan["steps"]]
        paths = self.paths(self.into, "@")
        self.output.progress(
            f"{len(paths)} paths changed; validating {', '.join(steps) or 'nothing'}",
        )
        if not steps:
            return
        name = f"land-{'-'.join(batch)}"
        code = self.shell.run("uv", "run", "tool", "validate", name, *chosen, tty=True, check=False)
        if code:
            summary = self.workspace.scratch / "validate" / name / "summary.txt"
            raise FailureError(
                what=f"landing {' '.join(batch)}",
                detail=f"validation failed (see {summary})",
            )

    def prune(self) -> None:
        """Delete each `rift/` bookmark (and its `base/`) whose commits main holds, copies included.

        A lane landed by copy (its working copy built on its work) or by another landing keeps its
        bookmark on the original; once main holds every commit of it, the bookmark is spent.
        """
        # A line holds the lanes it integrated, and lines of its own, on purpose.
        if self.into != "main":
            return
        stack = Stack(self.workspace, self.shell, self.output)
        named = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "bookmark",
            "list",
            "-T",
            'if(name.starts_with("rift/") && normal_target, name ++ "\\n", "")',
        ).split()
        spent = []
        for bookmark in named:
            revision = stack.commit(f'bookmarks(exact:"{bookmark}")')
            nodes = stack.nodes(revision, self.into)
            stacked = stack.stacked(nodes, revision, self.into)
            if len(stacked) == len(nodes) and set(stacked.values()) <= {self.into}:
                spent.append(bookmark.removeprefix("rift/"))
        for lane in spent:
            for bookmark in (f"rift/{lane}", Lane.bookmark(lane)):
                if self.one(f'present(bookmarks(exact:"{bookmark}"))', "change_id"):
                    self.shell.run("jj", "bookmark", "delete", "--quiet", f"exact:{bookmark}")
        if spent:
            self.output.progress(
                f"deleted the bookmarks of lanes {self.into} already holds: {' '.join(spent)}",
            )

    def release(self, lane: str, stacked: set[str]) -> None:
        """Delete a landed lane's bookmarks, and its workspace once nothing unlanded is in it.

        `stacked` names the changes this landing stacked: a commit under the lane's working copy
        that main lacks is spent only when it is one of them, an original the stack copied.
        """
        for bookmark in (f"rift/{lane}", Lane.bookmark(lane)):
            if self.one(f'present(bookmarks(exact:"{bookmark}"))', "change_id"):
                self.shell.run("jj", "bookmark", "delete", "--quiet", f"exact:{bookmark}")
        names = self.shell.read("jj", "workspace", "list", "-T", 'name ++ "\\n"').split()
        if lane not in names or lane == "default":
            return
        root = Path(self.shell.read("jj", "workspace", "root", "--name", lane).strip()).resolve()
        # jj records a workspace's files only when a command runs in it: an agent's edits since
        # its last jj command are on disk alone until this snapshot, and a stale workspace cannot
        # be snapshotted without losing them, so it is kept as it is.
        if self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
            self.output.warning(f"land: {lane} could not be snapshotted; keeping its workspace")
            return
        held = self.shell.read(
            "jj",
            "log",
            "--no-graph",
            "-r",
            f"::{lane}@ ~ ::{self.into} ~ empty()",
            "-T",
            'change_id ++ " " ++ change_id.short(8) ++ " " ++ description.first_line() ++ "\\n"',
        )
        unlanded = [
            named
            for change, named in (line.split(" ", 1) for line in held.splitlines() if line)
            if change not in stacked
        ]
        if unlanded:
            self.output.warning(
                f"land: {lane}@ stands on work {self.into} lacks; keeping its workspace: "
                + "; ".join(unlanded),
            )
            return
        copy = self.one(f"{lane}@", "commit_id")
        self.shell.run("jj", "workspace", "forget", lane)
        self.shell.run(
            "jj",
            "abandon",
            "--quiet",
            f"present({copy}) & empty() ~ ::{self.into}",
            check=False,
        )
        home = Lane(self.workspace, self.shell, self.output).home.resolve()
        if root.is_relative_to(home) and root != home:
            shutil.rmtree(root, ignore_errors=True)
        else:
            self.output.warning(f"land: {root} is outside {home}; forgot {lane}, kept its files")

    def paths(self, start: str, end: str) -> list[str]:
        """Return the paths the diff from `start` to `end` touches."""
        listed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "diff",
            "--name-only",
            "--from",
            start,
            "--to",
            end,
        )
        return listed.split()

    def one(self, revset: str, field: str) -> str:
        """Return `field` of the commits `revset` names, joined, or nothing for none."""
        return self.shell.read(
            "jj",
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            revset,
            "-T",
            field,
        ).strip()

    def fresh(self) -> None:
        """Keep the integration checkout current, its own writes kept.

        A lane's operation that rewrote what the checkout stands on leaves it stale mid-landing,
        so it is updated with what it wrote since the landing began (the regenerated files)
        carried across.
        """
        root = Path(self.shell.read("jj", "--ignore-working-copy", "workspace", "root").strip())
        Copies(self.shell, self.output, self.into).carry(
            "the integration checkout",
            root,
            self.began,
        )

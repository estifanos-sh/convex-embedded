from dataclasses import dataclass
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, Annotated, ClassVar

import typer

from tool.commands.lane import Lane
from tool.conflicts import Conflicts
from tool.core.command import Command
from tool.core.error import ConflictError, FailureError, InvalidError, RefusalError, ToolError
from tool.core.table import Table

if TYPE_CHECKING:
    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.table import Cell
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Node:
    """One commit of a move: its ids, its parents' commit ids, and whether other work needs it."""

    commit: str
    change: str
    parents: tuple[str, ...]
    held: bool
    title: str = ""


class Stack(Command):
    name = "stack"
    summary = "Stack lanes onto main; resolve generated conflicts."
    panel = "Integrate"
    examples = (
        ("tool stack toolux", "one lane's commits onto the local main"),
        ("tool stack a b --onto @", "two lanes, a then b, onto this change"),
    )
    FATES: ClassVar[dict[str, Cell]] = {
        "moved": ("↷ moved", "ok"),
        "copied": ("⧉ copied", "hit"),
        "stacked": ("= stacked", "dim"),
        "abandoned": ("⌫ abandoned", "dim"),
        "resolved": ("✓ resolved", "ok"),
        "conflict": ("✕ conflict", "fail"),
    }
    DUPLICATED: ClassVar[re.Pattern[str]] = re.compile(r"^Duplicated \S+ as (\S+) ", re.MULTILINE)
    PATCH: ClassVar[tuple[str, ...]] = (
        "diff --git",
        "new file",
        "deleted file",
        "rename",
        "+",
        "-",
    )

    def __init__(
        self,
        workspace: Workspace,
        shell: Shell,
        output: Output,
        extra: tuple[str, ...] = (),
    ) -> None:
        super().__init__(workspace, shell, output, extra)
        # Each commit the stack touched: its change, its fate, a note, and its title.
        self.fates: list[tuple[str, str, str, str]] = []
        # Each revision stacked, the revset it named, and the change at the top of its commits.
        self.tops: list[tuple[str, str, str]] = []

    @Command.line
    def run(
        self,
        revisions: Annotated[
            list[str],
            typer.Argument(
                metavar="LANE-OR-REV...",
                help=(
                    "In stacking order: a lane (its `rift/<lane>` bookmark, else its non-empty "
                    "working copy) or a revision. A commit other work builds on is copied, never "
                    "moved."
                ),
            ),
        ],
        *,
        onto: Annotated[str, typer.Option(help="The revision the stack starts from.")] = "main",
        workspace: Annotated[
            Path | None,
            typer.Option(help="The jj workspace.", show_default="this checkout"),
        ] = None,
    ) -> None:
        self.shell = self.shell.at(workspace or self.workspace.root)
        self.stack(revisions, onto)
        self.output.result(f"stack clean: {len(self.fates)} commits onto {onto}")

    def stack(self, revisions: list[str], onto: str) -> str:
        """Stack `revisions` onto `onto`, resolved; return the change id of the stack's top."""
        try:
            self.shell.run("jj", "workspace", "update-stale", "--quiet", check=False)
            destination = self.change(onto)
            for revision in revisions:
                revset = self.revset(revision)
                destination = self.move(self.commit(revset), destination)
                self.tops.append((revision, revset, destination))
            self.resolve(onto, destination)
            self.release(revisions)
        finally:
            if self.fates:
                self.output.table(self.table())
        return destination

    def table(self) -> Table:
        """Each commit the stack touched, bottom-up, and what became of it."""
        return Table(
            ("change", "fate", "", "title"),
            tuple(
                ((change[:8], "change"), self.FATES[fate], (note, "dim"), (title, ""))
                for change, fate, note, title in self.fates
            ),
            wide=3,
            fit=True,
        )

    def revset(self, revision: str) -> str:
        """Return the revset a lane or a revision names.

        A lane's work is its `rift/<lane>` bookmark: a finished lane's working copy may since
        have moved on, empty, to wherever the lane went next.
        """
        bookmark = f'bookmarks(exact:"rift/{revision}")'
        workspaces = self.shell.read("jj", "workspace", "list", "-T", 'name ++ "\\n"').split()
        if self.listed(bookmark):
            copy = f"{revision}@"
            if revision in workspaces and self.listed(f"({copy} ~ ::{bookmark}) ~ empty()"):
                self.output.warning(
                    f"stack: {copy} holds work rift/{revision} lacks; stacking the bookmark",
                )
            return bookmark
        if revision not in workspaces:
            return revision
        if not self.listed(f"{revision}@ ~ empty()"):
            raise RefusalError(
                action=f"stack lane {revision}",
                reason=f"it has no bookmark rift/{revision}, and {revision}@ is empty",
                fix=f"`jj bookmark set rift/{revision} -r <its work>`, or name the revision",
            )
        return f"{revision}@"

    def release(self, revisions: list[str]) -> None:
        """Delete the base bookmark each stacked lane recorded: its change has landed."""
        bookmarks = [
            bookmark
            for bookmark in map(Lane.bookmark, revisions)
            if self.listed(f'bookmarks(exact:"{bookmark}")')
        ]
        if bookmarks:
            names = [f"exact:{bookmark}" for bookmark in bookmarks]
            self.shell.run("jj", "bookmark", "delete", "--quiet", *names)

    def listed(self, revset: str) -> list[str]:
        """Return the commit ids `revset` names, none when it names what jj does not know."""
        return self.shell.read(
            "jj",
            "log",
            "-r",
            f"present({revset})",
            "--no-graph",
            "-T",
            'commit_id ++ "\\n"',
        ).split()

    def commit(self, revset: str) -> str:
        """Return the commit id of the one commit `revset` names."""
        return self.one(revset, "commit_id")

    def change(self, revset: str) -> str:
        """Return the change id of the one commit `revset` names.

        Resolution squashes into the stack, so a commit id taken before it names a hidden commit
        whose ancestors are the unresolved originals; a change id follows each rewrite.
        """
        return self.one(revset, "change_id")

    def one(self, revset: str, field: str) -> str:
        found = self.shell.capture(
            "jj",
            "log",
            "-r",
            revset,
            "--no-graph",
            "-T",
            f'{field} ++ "\\n"',
        )
        if found.returncode != 0:
            workspaces = self.shell.read("jj", "workspace", "list", "-T", 'name ++ " "').split()
            raise InvalidError(
                what=f"`{revset.removesuffix('@')}`",
                expected=f"a lane ({', '.join(workspaces)}) or a revision jj knows",
                received=found.stderr.strip().removeprefix("Error: "),
            )
        ids = found.stdout.split()
        if len(ids) != 1:
            raise InvalidError(what=revset, expected="exactly one change", received=len(ids))
        return ids[0]

    def nodes(self, revision: str, destination: str) -> list[Node]:
        """Return the commits to move, parents first.

        A commit is held when a commit outside the move descends from it, or when it is another
        workspace's working copy: rewriting it would carry or strand that work.
        """
        moved = f"({destination})..({revision})"
        outside = f"(({moved})::) ~ ({moved})"
        held = f"({moved}) & ::(({outside}) | (working_copies() ~ {revision}))"
        template = (
            f'if(self.contained_in("{held}"), "held", "free") ++ " " ++ commit_id ++ " " ++ '
            'change_id ++ " " ++ parents.map(|p| p.commit_id()).join(",") ++ " " ++ '
            'json(description.first_line()) ++ "\\n"'
        )
        listed = self.shell.read(
            "jj",
            "log",
            "-r",
            moved,
            "--reversed",
            "--no-graph",
            "-T",
            template,
        )
        nodes = []
        for line in listed.splitlines():
            kind, commit, change, parents, title = line.split(" ", 4)
            nodes.append(
                Node(
                    commit,
                    change,
                    tuple(parents.split(",")),
                    held=kind == "held",
                    title=json.loads(title),
                ),
            )
        return nodes

    def move(self, revision: str, destination: str) -> str:
        """Put `revision` and its ancestors `destination` lacks onto it; return the new top.

        A free commit is rebased and keeps its change id; a held one is duplicated, so the work
        building on it keeps the original. Nothing outside the move is rewritten.
        """
        nodes = self.nodes(revision, destination)
        stacked = self.stacked(nodes, revision, destination)
        if len(stacked) == len(nodes):
            self.fates += [(node.change, "stacked", "", node.title) for node in nodes]
            return self.change(stacked[revision])
        self.warn(revision, [node.commit for node in nodes if node.held])
        placed = dict(stacked)
        free = {node.commit for node in nodes if not node.held}
        for node in nodes:
            if node.commit in stacked:
                self.fates.append((node.change, "stacked", "", node.title))
                continue
            parents = dict.fromkeys(placed.get(parent, destination) for parent in node.parents)
            onto = [arg for parent in parents for arg in ("-o", parent)]
            if node.held:
                placed[node.commit] = self.duplicate(node.commit, onto)
                copy = placed[node.commit][:8]
                self.fates.append(
                    (node.change, "copied", f"as {copy}; work builds on it", node.title),
                )
            else:
                if not free.issuperset(node.parents) or set(stacked).intersection(node.parents):
                    self.shell.run("jj", "rebase", "--quiet", "-s", node.change, *onto)
                placed[node.commit] = node.change
                self.fates.append((node.change, "moved", "", node.title))
        top = self.change(placed[revision])
        # A free original an earlier stack already copied has nothing left building on it.
        spent = [node for node in nodes if node.commit in stacked and not node.held]
        abandoned = set(self.abandon([node.commit for node in spent]))
        self.fates += [
            (node.change, "abandoned", "the stack holds a copy", node.title)
            for node in spent
            if node.commit in abandoned
        ]
        return top

    def abandon(self, commits: list[str]) -> list[str]:
        """Abandon those of `commits` that are still visible; return them.

        `jj abandon a b` fails whole when one of them is gone.
        """
        # A hidden commit still resolves by its id, so only the visible ones are kept.
        named = "|".join(f"present({commit})" for commit in commits)
        visible = self.listed(f"({named}) & ::visible_heads()") if commits else []
        if visible:
            self.shell.run("jj", "abandon", "--quiet", *visible)
        return visible

    def stacked(self, nodes: list[Node], revision: str, destination: str) -> dict[str, str]:
        """Map the leading commits of the move to the copies of them an earlier stack made.

        A copy sits either in `destination`'s ancestry, or above it when that stack stopped at a
        hand conflict; each commit's copy must sit on its parent's copy. It is recognised by
        `copy` among the commits with its title; one with the title that is not a copy is
        reported, and the commit is stacked again.
        """
        listed = self.shell.read(
            "jj",
            "log",
            "-r",
            f"((::({destination}) | ({destination})::) ~ ::({revision})) ~ root()",
            "--no-graph",
            "-T",
            'commit_id ++ " " ++ change_id ++ " " ++ parents.map(|p| p.commit_id()).join(",")'
            ' ++ " " ++ json(description.first_line()) ++ "\\n"',
        )
        titled: dict[str, list[tuple[str, str, set[str]]]] = {}
        for line in listed.splitlines():
            commit, change, parents, title = line.split(" ", 3)
            titled.setdefault(json.loads(title), []).append(
                (commit, change, set(parents.split(","))),
            )
        above = set(self.listed(f"({destination}):: ~ ({destination})"))
        stacked: dict[str, str] = {}
        for node in nodes:
            inside = set(node.parents) & {n.commit for n in nodes}
            if not set(stacked).issuperset(inside):
                break
            wanted = {stacked[parent] for parent in inside}
            placed = [
                (commit, change)
                for commit, change, parents in titled.get(node.title, [])
                if commit not in above or wanted <= parents or not wanted
            ]
            match = next(
                (commit for commit, change in placed if self.copy(node, commit, change)),
                None,
            )
            if match is None:
                for commit, _ in placed:
                    self.output.warning(
                        f"stack: {commit[:12]} is a near match for {node.commit[:12]} "
                        f"({node.title}): the title agrees, the patch does not; stacking it again",
                    )
                break
            stacked[node.commit] = match if match in above else destination
        return stacked

    def copy(self, node: Node, commit: str, change: str) -> bool:
        """Whether `commit` is a copy of `node`, however an integration has amended it since.

        It is, when it is a version of the same change or was rewritten from `node` (`jj evolog`
        records a duplicate's original), or when it has `node`'s description and every line
        `node` changes outside the generated files: a fixup squashed into it, or its contracts
        regenerated, adds or rewrites lines of its own.
        """
        if change == node.change:
            return True
        evolved = self.shell.read(
            "jj",
            "evolog",
            "-r",
            commit,
            "--no-graph",
            "-T",
            'commit.commit_id() ++ "\\n"',
        ).split()
        if node.commit in evolved:
            return True
        return self.description(commit) == self.description(node.commit) and self.patch(
            node.commit,
        ) <= self.patch(commit)

    def description(self, commit: str) -> str:
        found = self.shell.read("jj", "log", "-r", commit, "--no-graph", "-T", "json(description)")
        return json.loads(found)

    def patch(self, commit: str) -> set[str]:
        """Return what `commit` changes outside the generated files, as a set of lines.

        Line numbers and context, which a base moves, are left out.
        """
        diff = self.shell.read("jj", "diff", "--git", "--color", "never", "-r", commit)
        lines: set[str] = set()
        generated = False
        for line in diff.splitlines():
            if line.startswith("diff --git "):
                path = line.removeprefix("diff --git a/").split(" b/", 1)[0]
                generated = Conflicts.GENERATED.match(path) is not None
            if not generated and line.startswith(self.PATCH):
                lines.add(line)
        return lines

    def duplicate(self, commit: str, onto: list[str]) -> str:
        """Copy `commit` onto `onto`; return the copy's change id."""
        result = self.shell.capture("jj", "duplicate", "--color", "never", "-r", commit, *onto)
        copied = self.DUPLICATED.search(result.stdout + result.stderr)
        if result.returncode != 0 or copied is None:
            raise FailureError(what=f"`jj duplicate {commit[:12]}`", detail=result.stderr.strip())
        return copied.group(1)

    def warn(self, revision: str, held: list[str]) -> None:
        """Name every other workspace whose work builds on a commit this move copies."""
        if not held:
            return
        building = self.shell.read(
            "jj",
            "log",
            "-r",
            f"(working_copies() & ({'|'.join(held)})::) ~ {revision}",
            "--no-graph",
            "-T",
            'working_copies ++ "\\n"',
        ).split()
        for workspace in sorted(set(building)):
            self.output.warning(
                f"stack: {workspace} builds on what {revision[:12]} stacks; it keeps the "
                f"originals, and the stack takes copies of {len(held)} shared commits",
            )

    def resolve(self, base: str, top: str) -> None:
        """Resolve a rebased stack bottom-up, the way jj documents it."""
        conflicts = Conflicts(self.workspace, self.shell)
        while True:
            change = self.shell.read(
                "jj",
                "log",
                "-r",
                f"roots(({base})..({top}) & conflicts())",
                "--no-graph",
                "-T",
                "change_id.short()",
            ).strip()
            if not change:
                return
            self.shell.run("jj", "new", change, "--quiet")
            listed = conflicts.read()
            regen = [path for path in listed if Conflicts.GENERATED.match(path)]
            hand = [path for path in listed if not Conflicts.GENERATED.match(path)]
            if hand:
                self.refuse(change, base, {path: listed[path] for path in hand})
            # A merge commit has several parents; the choice does not matter, since the generated
            # files are regenerated from the commit's own sources.
            parents = self.shell.read(
                "jj",
                "log",
                "-r",
                change,
                "--no-graph",
                "-T",
                'parents.map(|p| p.commit_id()).join(" ")',
            ).split()
            try:
                conflicts.regenerate(parents[0], regen)
            except ToolError as failure:
                raise FailureError(what=f"generation at {change}", detail=str(failure)) from None
            self.shell.run("jj", "squash", "--quiet")
            self.fates.append((change, "resolved", f"{len(regen)} generated files", ""))

    def refuse(self, change: str, base: str, hand: dict[str, str]) -> None:
        """Stop at `change`'s hand-written conflicts, naming the lane whose rebase fixes them."""
        title = self.shell.read(
            "jj",
            "log",
            "-r",
            change,
            "--no-graph",
            "-T",
            "description.first_line()",
        ).strip()
        self.fates.append((change, "conflict", " ".join(hand), title))
        lane, revset = next(
            (
                (revision, revset)
                for revision, revset, top in self.tops
                if self.listed(f"{change} & ::{top}")
            ),
            (change, change),
        )
        target = f"rift/{lane}" if revset.startswith("bookmarks(") else revset
        files = "; ".join(
            f"{path} (deleted on one side, changed on the other)"
            if "deletion" in kind
            else f"{path} ({kind})"
            for path, kind in hand.items()
        )
        raise ConflictError(
            lane=lane,
            action=f"stack {lane} past {change} ({title})",
            reason=f"{lane} conflicts with {base} by hand in {files}",
            fix=f"rebase {lane} onto {base} in its own workspace (`jj rebase -b {target} -d "
            f"{base}`), resolve the conflict there, then stack it again",
        )

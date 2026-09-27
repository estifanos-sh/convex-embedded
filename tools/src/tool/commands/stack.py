from dataclasses import dataclass
import json
from pathlib import Path
import re
from typing import TYPE_CHECKING, ClassVar, override

from tool.conflicts import Conflicts
from tool.core.command import Command
from tool.core.error import FailureError, InvalidError, RefusalError, ToolError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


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
    summary = (
        "Stack lanes or revisions linearly onto --onto (default: main), in the order given, "
        "moving each and only its ancestors the destination lacks; a commit other work builds on "
        "is copied, never moved. Then resolve the stack bottom-up: regenerate generated files at "
        "each conflicted commit; stop at the first hand-written conflict and name it."
    )
    DUPLICATED: ClassVar[re.Pattern[str]] = re.compile(r"^Duplicated \S+ as (\S+) ", re.MULTILINE)
    PATCH: ClassVar[tuple[str, ...]] = (
        "diff --git",
        "new file",
        "deleted file",
        "rename",
        "+",
        "-",
    )

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument(
            "revisions",
            nargs="+",
            metavar="lane-or-rev",
            help="a jj workspace name (its working-copy change) or a revision",
        )
        parser.add_argument(
            "--onto",
            default="main",
            help="the revision the stack starts from (default: the local main)",
        )
        parser.add_argument(
            "--workspace",
            type=Path,
            help="the jj workspace (default: this checkout)",
        )

    @override
    def run(self, args: Namespace) -> None:
        self.shell = self.shell.at(args.workspace or self.workspace.root)
        self.shell.run("jj", "workspace", "update-stale", check=False)
        destination = self.change(args.onto)
        for revision in args.revisions:
            destination = self.move(self.commit(self.revset(revision)), destination)
        self.resolve(args.onto, destination)

    def revset(self, revision: str) -> str:
        """Return the revset a workspace name or a revision names."""
        workspaces = self.shell.read("jj", "workspace", "list", "-T", 'name ++ "\\n"').split()
        return f"{revision}@" if revision in workspaces else revision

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
        found = self.shell.read("jj", "log", "-r", revset, "--no-graph", "-T", f'{field} ++ "\\n"')
        ids = found.split()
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
            self.output.item(("= ", "dim"), f"{revision[:12]} is already on {destination[:12]}")
            return self.change(stacked[revision])
        self.warn(revision, [node.commit for node in nodes if node.held])
        placed = dict(stacked)
        free = {node.commit for node in nodes if not node.held}
        for node in nodes:
            if node.commit in stacked:
                continue
            parents = dict.fromkeys(placed.get(parent, destination) for parent in node.parents)
            onto = [arg for parent in parents for arg in ("-o", parent)]
            if node.held:
                placed[node.commit] = self.duplicate(node.commit, onto)
                self.output.item(("⧉ ", "hit"), f"copied {node.change[:8]}", node.title)
            else:
                if not free.issuperset(node.parents) or set(stacked).intersection(node.parents):
                    self.shell.run("jj", "rebase", "--quiet", "-s", node.change, *onto)
                placed[node.commit] = node.change
                self.output.item(("↷ ", "ok"), f"moved  {node.change[:8]}", node.title)
        top = self.change(placed[revision])
        # A free original an earlier stack already copied has nothing left building on it.
        spent = [node.change for node in nodes if node.commit in stacked and not node.held]
        if spent:
            self.shell.run("jj", "abandon", "--quiet", *spent)
            self.output.item(
                ("⌫ ", "dim"),
                f"abandoned {len(spent)} commits the stack already holds",
            )
        return top

    def stacked(self, nodes: list[Node], revision: str, destination: str) -> dict[str, str]:
        """Map the leading commits of the move to the copies of them an earlier stack made.

        A copy has its original's description and patch, ignoring line numbers and context. It
        sits either in `destination`'s ancestry, or above it when that stack stopped at a hand
        conflict; each commit's copy must sit on its parent's copy.
        """
        listed = self.shell.read(
            "jj",
            "log",
            "-r",
            f"((::({destination}) | ({destination})::) ~ ::({revision})) ~ root()",
            "--no-graph",
            "-T",
            'commit_id ++ " " ++ parents.map(|p| p.commit_id()).join(",") ++ " "'
            ' ++ json(description) ++ "\\n"',
        )
        described: dict[str, list[tuple[str, set[str]]]] = {}
        for line in listed.splitlines():
            commit, parents, text = line.split(" ", 2)
            described.setdefault(json.loads(text), []).append((commit, set(parents.split(","))))
        above = set(
            self.shell.read(
                "jj",
                "log",
                "-r",
                f"({destination}):: ~ ({destination})",
                "--no-graph",
                "-T",
                'commit_id ++ "\\n"',
            ).split(),
        )
        stacked: dict[str, str] = {}
        for node in nodes:
            inside = set(node.parents) & {n.commit for n in nodes}
            if not set(stacked).issuperset(inside):
                break
            patch = self.patch(node.commit)
            wanted = {stacked[parent] for parent in inside}
            match = next(
                (
                    commit
                    for commit, parents in described.get(self.description(node.commit), [])
                    if self.patch(commit) == patch
                    and (commit not in above or wanted <= parents or not wanted)
                ),
                None,
            )
            if match is None:
                break
            stacked[node.commit] = match if match in above else destination
        return stacked

    def description(self, commit: str) -> str:
        found = self.shell.read("jj", "log", "-r", commit, "--no-graph", "-T", "json(description)")
        return json.loads(found)

    def patch(self, commit: str) -> str:
        """Return what `commit` changes, without the line numbers and context a base moves."""
        diff = self.shell.read("jj", "diff", "--git", "--color", "never", "-r", commit)
        return "\n".join(line for line in diff.splitlines() if line.startswith(self.PATCH))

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
                self.output.item(("✓ ", "ok"), "stack clean")
                return
            self.shell.run("jj", "new", change, "--quiet")
            listed = conflicts.read()
            regen = [path for path in listed if Conflicts.GENERATED.match(path)]
            hand = [path for path in listed if not Conflicts.GENERATED.match(path)]
            if hand:
                title = self.shell.read(
                    "jj",
                    "log",
                    "-r",
                    change,
                    "--no-graph",
                    "-T",
                    "description.first_line()",
                )
                action = f"regenerate past {change} ({title.strip()})"
                raise RefusalError(action=action, reason=f"resolve by hand: {' '.join(hand)}")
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
            self.output.item(("✓ ", "ok"), f"resolved {change}", f"{len(regen)} generated files")

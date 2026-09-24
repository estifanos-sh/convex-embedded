from pathlib import Path
from typing import TYPE_CHECKING, override

from tool.conflicts import Conflicts
from tool.core.command import Command
from tool.core.error import FailureError, InvalidError, RefusalError, ToolError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Stack(Command):
    name = "stack"
    summary = (
        "Stack lanes or revisions linearly onto --onto (default: trunk()), in the order given, "
        "then resolve the stack bottom-up: regenerate generated files at each conflicted commit; "
        "stop at the first hand-written conflict and name it."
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
            default="trunk()",
            help="the revision the stack starts from (default: trunk())",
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
        changes = [self.change(revision) for revision in args.revisions]
        destination = args.onto
        for change in changes:
            self.shell.run("jj", "rebase", "-b", change, "-d", destination)
            destination = change
        self.resolve(args.onto, changes[-1])

    def change(self, revision: str) -> str:
        """Return the change id a workspace name or a revision names."""
        workspaces = {
            line.split(":", 1)[0]
            for line in self.shell.read("jj", "workspace", "list").splitlines()
        }
        revset = f"{revision}@" if revision in workspaces else revision
        found = self.shell.read(
            "jj",
            "log",
            "-r",
            revset,
            "--no-graph",
            "-T",
            'change_id.short() ++ "\\n"',
        ).split()
        if len(found) != 1:
            raise InvalidError(what=revision, expected="exactly one change", received=len(found))
        return found[0]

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
                self.shell.say("stack clean")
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
            self.shell.say(f"resolved {change}: {len(regen)} generated files")

from pathlib import Path
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError, RefusalError
from tool.notes.adoption import Adoption
from tool.notes.collector import Collector
from tool.notes.crate import Crate
from tool.notes.kind import Kind
from tool.notes.locks import Locks
from tool.notes.nightly import Nightly
from tool.notes.npm import Npm
from tool.notes.pypi import Pypi
from tool.notes.report import Report
from tool.notes.web import Web

if TYPE_CHECKING:
    from tool.core.output import Output
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.notes.bump import Bump


class Changelog:
    """The release notes of what an update moved, written to `target/tool/update/`.

    An update lands as a stack opened by a commit titled `deps: move …` (ports and the nightly's
    `toolchain:` commit follow it); `since` reports what moved from that commit's parent to the
    working copy, so it regenerates the last update's report with whatever moved after it.
    """

    UPDATE: ClassVar[str] = 'latest(::@ & description(regex:"^deps: move"))'

    def __init__(self, workspace: Workspace, shell: Shell, output: Output) -> None:
        self.workspace = workspace
        self.shell = shell
        self.output = output
        self.web = Web(shell)

    @property
    def folder(self) -> Path:
        return self.workspace.scratch / "update"

    def locks(self) -> Locks:
        """Return the pins the working copy holds."""
        root = self.workspace.root
        return Locks.read(
            lambda name: (root / name).read_text() if (root / name).is_file() else None,
        )

    def at(self, revision: str) -> Locks:
        """Return the pins `revision` holds."""
        return Locks.read(lambda name: self.show(revision, name))

    def show(self, revision: str, name: str) -> str | None:
        try:
            return self.shell.read("jj", "file", "show", "-r", revision, "--", name)
        except FailureError, OSError:
            return None

    def since(self) -> Report:
        """Report what moved from before the latest update commit to the working copy."""
        found = self.shell.capture(
            "jj", "log", "--no-graph", "-r", self.UPDATE, "-T",
            'commit_id.short() ++ " " ++ description.first_line()',
        )  # fmt: skip
        line = found.stdout.strip()
        if found.returncode != 0 or not line:
            raise RefusalError(
                action="report the last update's release notes",
                reason="no ancestor of the working copy is titled `deps: move …`",
                fix="run `uv run tool update` to move the dependencies and report them",
            )
        commit, _, title = line.partition(" ")
        return self.write(self.at(f"{commit}-").moves(self.locks()), f"before {commit} ({title})")

    def write(self, bumps: tuple[Bump, ...], against: str) -> Report:
        cargo = Path(self.shell.env.get("CARGO_HOME") or Path.home() / ".cargo")
        sources = {
            Kind.NPM: Npm(self.web),
            Kind.CRATE: Crate(self.web, cargo),
            Kind.PYPI: Pypi(self.web),
            Kind.NIGHTLY: Nightly(self.web),
        }
        with self.output.task(f"release notes for {len(bumps)} moved") as task:
            if bumps:
                _ = self.web.signed
            entries = Collector(self.folder / "notes", sources).collect(bumps)
            candidates = Adoption(self.workspace.root, self.shell).candidates(entries)
            report = Report(against, entries, candidates)
            path = report.write(self.folder)
            task.update(report.summary)
        self.output.result(f"release notes: {report.summary}")
        self.output.result(f"report: {path}")
        return report

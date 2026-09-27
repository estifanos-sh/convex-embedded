import os
import shutil
import subprocess
from typing import TYPE_CHECKING

from tool.commands.stack import Stack
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

JJ = shutil.which("jj") or "jj"


class Repo:
    """A throwaway jj repository driven the way a lane drives its own."""

    def __init__(self, root: Path) -> None:
        self.root = root / "repo"
        self.root.mkdir()
        config = root / "jj.toml"
        config.write_text('[user]\nname = "Test"\nemail = "test@example.com"\n')
        self.env = {**os.environ, "JJ_CONFIG": str(config)}
        self.jj("git", "init")

    def jj(self, *args: str, cwd: Path | None = None) -> str:
        return subprocess.run(
            [JJ, "--color", "never", *args],
            cwd=cwd or self.root,
            env=self.env,
            capture_output=True,
            text=True,
            check=True,
        ).stdout

    def commit(self, name: str, parent: str = "root()") -> str:
        """Add a commit writing `name` on `parent`; return its change id."""
        self.jj("new", "--quiet", parent, "-m", name)
        (self.root / name).write_text(name)
        return self.field("@", "change_id")

    def workspace(self, name: str, parent: str) -> str:
        self.jj(
            "workspace",
            "add",
            "--quiet",
            "--name",
            name,
            str(self.root.parent / name),
            "-r",
            parent,
        )
        return self.field(f"{name}@", "change_id")

    def lane(self, name: str, parent: str) -> str:
        """Add a lane workspace on `parent` whose working copy writes `name`."""
        change = self.workspace(name, parent)
        where = self.root.parent / name
        self.jj("describe", "--quiet", "-m", name, cwd=where)
        (where / name).write_text(name)
        self.jj("status", cwd=where)
        return change

    def field(self, revset: str, name: str) -> str:
        return self.jj("log", "-r", revset, "--no-graph", "-T", name).strip()

    def parents(self, revset: str) -> list[str]:
        return self.jj(
            "log",
            "-r",
            revset,
            "--no-graph",
            "-T",
            'parents.map(|p| p.description().first_line()).join(" ")',
        ).split()

    def described(self, revset: str) -> list[str]:
        return self.jj(
            "log",
            "-r",
            revset,
            "--reversed",
            "--no-graph",
            "-T",
            'description.first_line() ++ "\\n"',
        ).splitlines()

    def stack(self, *revisions: str, onto: str) -> None:
        shell = Shell(self.root, self.env)
        command = Stack(Workspace(self.root), shell, Output())
        command.run(list(revisions), onto=onto)

from typing import TYPE_CHECKING

from tool.commands.generate import Generate

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Conflicts:
    """The conflicted files of the working-copy commit, and the generated ones among them."""

    @staticmethod
    def generated(path: str) -> bool:
        """Whether a conflict in `path` is resolved by regenerating it, never by hand."""
        return Generate.writes(path)

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def read(self) -> dict[str, str]:
        """Map each conflicted path to jj's account of it (`2-sided conflict`, say)."""
        listed = self.shell.read("jj", "resolve", "--list", check=False)
        return {
            path: kind.strip()
            for path, _, kind in (line.partition(" ") for line in listed.splitlines())
            if path
        }

    def regenerate(self, source: str, files: list[str]) -> None:
        """Restore generated files from `source`, then regenerate them from this commit."""
        if files:
            self.shell.run("jj", "restore", "--from", source, *files)
        if "pnpm-lock.yaml" in files:
            self.shell.run("pnpm", "install", "--offline", "--silent")
        if "Cargo.lock" in files:
            self.shell.read("cargo", "metadata", "--format-version", "1")
        # The tree's own generator, as a child process: a lane that adds a declared constant also
        # teaches the generator to write it, and this process's generator predates that, so it
        # would render the contracts without it and the crates naming it could not compile.
        self.shell.run("uv", "run", "tool", "generate")

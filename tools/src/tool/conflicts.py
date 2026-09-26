import re
from typing import TYPE_CHECKING, ClassVar

from tool.commands.generate import Generate

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Conflicts:
    """The conflicted files of the working-copy commit, and the generated ones among them."""

    # Files a generator writes; a conflict in one is resolved by regenerating it, never by hand.
    GENERATED: ClassVar[re.Pattern[str]] = re.compile(
        r"^(crates/storage/src/contract\.rs|crates/mobile/src/dispatch\.rs"
        r"|packages/embedded/src/(contract/generated|expo/contract|storage/contract"
        r"|browser/coordinator/contract)\.ts|packages/embedded/src/component/_generated/.*"
        r"|Cargo\.lock|pnpm-lock\.yaml|tools/size\.json)$",
    )
    # Each lane accepts its own bytes, so the size baseline merges both sides' changes (`tool size
    # --merge`) instead of taking one; the size gate then measures the stacked build against it.
    SIZE: ClassVar[str] = "tools/size.json"

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def read(self) -> list[str]:
        listed = self.shell.read("jj", "resolve", "--list", check=False)
        return [line.split()[0] for line in listed.splitlines() if line.strip()]

    def regenerate(self, source: str, files: list[str]) -> None:
        """Restore generated files from `source`, then regenerate them from this commit."""
        if self.SIZE in files:
            self.shell.run(
                "jj",
                "resolve",
                "--config",
                'merge-tools.size.program="uv"',
                "--config",
                'merge-tools.size.merge-args=["run", "tool", "size", "--merge", "$base", "$left",'
                ' "$right", "$output"]',
                "--tool",
                "size",
                self.SIZE,
            )
            files = [path for path in files if path != self.SIZE]
        if files:
            self.shell.run("jj", "restore", "--from", source, *files)
        if "pnpm-lock.yaml" in files:
            self.shell.run("pnpm", "install", "--offline", "--silent")
        if "Cargo.lock" in files:
            self.shell.read("cargo", "metadata", "--format-version", "1")
        Generate(self.workspace, self.shell, self.shell.output).write()

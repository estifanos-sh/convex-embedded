from pathlib import Path
import shutil
from typing import TYPE_CHECKING, override

from tool.core.command import Command
from tool.core.error import RefusalError

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Lane(Command):
    """`tool lane`: a jj workspace for a lane, ready to build."""

    name = "lane"
    summary = (
        "A jj workspace from a base, with this checkout's .env.local files, installed, on its own "
        "`rift: <name>` change."
    )
    SKIP = frozenset({"node_modules", ".jj", ".git", "target", "dist", ".venv"})

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("name")
        parser.add_argument(
            "--base",
            default="@",
            help="the revision the lane starts from (default: @)",
        )
        parser.add_argument(
            "--path",
            type=Path,
            help=(
                "where it goes (default: $CONVEX_EMBEDDED_LANES or "
                "~/dev/.rifts/convex-embedded, then w-<name>)"
            ),
        )

    @override
    def run(self, args: Namespace) -> None:
        """Add the lane's workspace: its env files, its install, its own change."""
        path: Path = args.path or self.home / f"w-{args.name}"
        if path.exists():
            raise RefusalError(action=f"create a lane at {path}", reason="it already exists")
        self.shell.run("jj", "workspace", "add", "--name", args.name, path, "-r", args.base)
        for relative in self.env_files():
            (path / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(self.workspace.root / relative, path / relative)
            self.output.item(("⧉ ", "hit"), f"copied {relative}")
        lane = self.shell.at(path)
        lane.run("pnpm", "install", "--offline")
        # `workspace add` already gave the lane a fresh change of its own on the base; naming it is
        # what `jj new -m` would do without stacking a second empty change.
        lane.run("jj", "describe", "-m", f"rift: {args.name}")
        self.output.item(("✓ ", "ok"), f"lane {args.name} ready", str(path))

    @property
    def home(self) -> Path:
        configured = self.workspace.value("CONVEX_EMBEDDED_LANES")
        return Path(configured) if configured else Path.home() / "dev/.rifts/convex-embedded"

    def env_files(self) -> list[Path]:
        """Return every untracked `.env.local` in the checkout, relative to its root."""
        root = self.workspace.root
        found: list[Path] = []
        for directory, subdirectories, files in root.walk():
            subdirectories[:] = [name for name in subdirectories if name not in self.SKIP]
            if ".env.local" in files:
                found.append((directory / ".env.local").relative_to(root))
        return sorted(found)

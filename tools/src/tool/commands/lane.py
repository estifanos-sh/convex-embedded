from pathlib import Path
import shutil
from typing import Annotated

import typer

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.error import RefusalError
from tool.core.lock import Lock
from tool.core.table import Table
from tool.core.workspace import Workspace


class Lane(Command):
    """`tool lane`: a jj workspace for a lane, ready to build."""

    name = "lane"
    summary = "Add a lane: a jj workspace with env files, installed, built."
    panel = "Set up"
    examples = (
        ("tool lane toolux", "a lane on the local main, at w-toolux"),
        ("tool lane fix --base rift/toolux", "a lane stacked on another lane's work"),
    )
    SKIP = frozenset({"node_modules", ".jj", ".git", "target", "dist", ".venv"})

    @Command.line
    def run(
        self,
        name: Annotated[str, typer.Argument(help="The lane's name; its change is `rift: NAME`.")],
        *,
        # Never the integration checkout's `@`: a landing moves it, so a lane started there can
        # begin on another lane's unlanded work.
        base: Annotated[str, typer.Option(help="The revision the lane starts from.")] = "main",
        path: Annotated[
            Path | None,
            typer.Option(
                help="Where it goes.",
                show_default="$CONVEX_EMBEDDED_LANES or ~/dev/.rifts/convex-embedded, then w-NAME",
            ),
        ] = None,
    ) -> None:
        """Add the lane's workspace: its env files, its install and `dist`, its own change."""
        path = (path or self.home / f"w-{name}").resolve()
        if path.exists():
            raise RefusalError(
                action=f"create lane {name} at {path}",
                reason="that path already exists",
                fix=f"work there (`cd {path}`), or name another lane or --path",
            )
        self.shell.run("jj", "workspace", "add", "--name", name, path, "-r", base)
        # jj moves a bookmark with every rewrite of its commit, so the lane's own change stays
        # the commits above it however the base is amended, rebased or stacked.
        mark = self.bookmark(name)
        self.shell.run("jj", "bookmark", "set", "--quiet", "--allow-backwards", mark, "-r", base)
        self.cache()
        copied = self.env_files()
        for relative in copied:
            (path / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(self.workspace.root / relative, path / relative)
        lane = self.shell.at(path)
        lane.run("pnpm", "install", "--offline")
        # `vp check` resolves the package's own entrypoints through `dist/`, which the lane's
        # tracked generated files already match, so the cached `build:ts` is all it needs.
        Build(Workspace(path), lane, self.output).ts()
        # `workspace add` already gave the lane a fresh change of its own on the base; naming it is
        # what `jj new -m` would do without stacking a second empty change.
        lane.run("jj", "describe", "-m", f"rift: {name}")
        change = lane.read(
            "jj",
            "log",
            "--no-graph",
            "-r",
            "@-",
            "-T",
            'change_id.short(8) ++ " " ++ description.first_line()',
        ).strip()
        self.output.table(self.ready(name, path, change, copied))

    def cache(self) -> None:
        """Restart the compile cache so its base directories name the new lane too.

        sccache reads SCCACHE_BASEDIRS once, when its server starts, and the wrapper lists every
        checkout; a server started before this lane existed would key the lane's crates by its
        full path and share nothing with the others. A running build would lose its compiles to
        the restart, so while one holds the jobserver the lane waits for the server's idle exit.
        """
        users = Lock.open(Budget.open(self.shell.env).directory / "users.lock", block=False)
        if users is None:
            return
        try:
            self.shell.run("sccache", "--stop-server", check=False)
        finally:
            users.close()

    @staticmethod
    def bookmark(name: str) -> str:
        """Return the bookmark that records the commit lane `name` was created on."""
        return f"base/{name}"

    @staticmethod
    def ready(name: str, path: Path, base: str, copied: list[Path]) -> Table:
        """Say where the lane is, what it holds, and what finishes it."""
        rows = (
            (("lane", "label"), (name, "ok")),
            (("path", "label"), (str(path), "")),
            (("base", "label"), (base[:72], "dim")),
            (("env", "label"), (", ".join(map(str, copied)) or "no .env.local files", "dim")),
            (("next", "label"), (f"cd {path}", "hit")),
            (("", ""), ("cargo fmt && vp fmt && uv run tool generate", "hit")),
            (("", ""), ("uv run tool check", "hit")),
            (("", ""), (f"jj describe -m '...' && jj bookmark set rift/{name} -r @", "hit")),
        )
        return Table(("", ""), rows)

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

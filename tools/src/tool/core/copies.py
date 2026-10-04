from __future__ import annotations

from pathlib import Path
import time
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from tool.core.output import Output
    from tool.core.shell import Shell


class Copies:
    """The working copies of every workspace but the one an operation runs in, kept whole.

    jj records a workspace's files only when a command runs in it, so an agent's edits since its
    last command are on disk alone. An operation elsewhere that rewrites the commit a workspace
    stands on leaves it stale, and `jj workspace update-stale` checks the rewritten commit out over
    those files. So every workspace is snapshotted before the operation, and afterwards each one
    left stale is updated with the files edited since its snapshot carried across the update.
    """

    # Trees no edit of an agent's lives in, which a scan of a lane would otherwise read whole.
    SKIP = frozenset({".jj", ".git", "node_modules", "target", "dist", ".venv", ".convex"})

    def __init__(self, shell: Shell, output: Output) -> None:
        self.shell = shell
        self.output = output

    def roots(self) -> dict[str, Path]:
        """Every other workspace's root that is on disk, by name."""
        listed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "workspace",
            "list",
            "-T",
            'name ++ "\\n"',
        )
        here = self.shell.read("jj", "--ignore-working-copy", "workspace", "root").strip()
        roots: dict[str, Path] = {}
        for name in listed.split():
            root = self.shell.read(
                "jj",
                "--ignore-working-copy",
                "workspace",
                "root",
                "--name",
                name,
                check=False,
            ).strip()
            if root and Path(root).is_dir() and Path(root).resolve() != Path(here).resolve():
                roots[name] = Path(root)
        return roots

    def record(self) -> dict[str, float]:
        """Snapshot every other workspace; return when each snapshot began, by name.

        A workspace already stale cannot be snapshotted without losing its unrecorded files, so it
        is named and left as it is.
        """
        marks: dict[str, float] = {}
        for name, root in self.roots().items():
            began = time.time()
            if self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
                self.output.warning(f"land: {name} is stale already; left as it is")
                continue
            marks[name] = began
        return marks

    def refresh(self, marks: dict[str, float]) -> None:
        """Bring each recorded workspace the operation left stale up to date, keeping its edits."""
        roots = self.roots()
        for name, began in marks.items():
            root = roots.get(name)
            if root is not None:
                self.carry(name, root, began)

    def carry(self, name: str, root: Path, began: float) -> None:
        """Snapshot the workspace at `root`, updating it with its edits kept when it is stale.

        Every file written since `began` is carried across the update and recorded, so no edit
        is lost.
        """
        if not self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
            return
        edited = {path: path.read_bytes() for path in self.edited(root, began)}
        self.shell.run("jj", "workspace", "update-stale", "--quiet", cwd=root)
        for path, content in edited.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
        self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root)
        carried = ", ".join(str(path.relative_to(root)) for path in edited) or "nothing"
        self.output.warning(f"land: updated stale {name}, carrying {carried}")

    def edited(self, root: Path, since: float) -> list[Path]:
        """Return the files under `root` written since `since`, outside the trees no edit is in."""
        found: list[Path] = []
        for directory, folders, files in root.walk():
            folders[:] = [folder for folder in folders if folder not in self.SKIP]
            for name in files:
                path = directory / name
                if path.is_file() and path.stat().st_mtime >= since:
                    found.append(path)
        return found

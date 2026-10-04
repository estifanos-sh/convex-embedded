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

    def record(self) -> dict[str, tuple[float, str]]:
        """Snapshot every other workspace; return when each snapshot began and what it recorded.

        A workspace already stale cannot be snapshotted without losing its unrecorded files, so it
        is named and left as it is.
        """
        marks: dict[str, tuple[float, str]] = {}
        for name, root in self.roots().items():
            began = time.time()
            if self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
                self.output.warning(f"land: {name} is stale already; left as it is")
                continue
            recorded = self.shell.read(
                "jj",
                "--ignore-working-copy",
                "log",
                "--no-graph",
                "-r",
                f"{name}@",
                "-T",
                "commit_id",
            ).strip()
            marks[name] = (began, recorded)
        return marks

    def refresh(self, marks: dict[str, tuple[float, str]]) -> None:
        """Bring each recorded workspace the operation left stale up to date, keeping its edits."""
        roots = self.roots()
        for name, (began, recorded) in marks.items():
            root = roots.get(name)
            if root is not None:
                self.carry(name, root, began, recorded)

    def carry(self, name: str, root: Path, began: float, recorded: str) -> None:
        """Snapshot the workspace at `root`, updating it with its edits kept when it is stale.

        Every file written since `began` is carried across the update, and every file the
        `recorded` snapshot holds that is gone from disk is deleted after it, then recorded: no
        edit, and no deletion, is lost. A file the rewrite brought that the snapshot never held
        is the rewrite's own, never a deletion. Edits are carried onto a change of their own when
        the update leaves the workspace on a commit main holds, so a carry never rewrites main.
        """
        if not self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
            return
        edited = {path: path.read_bytes() for path in self.edited(root, began)}
        deleted = self.deleted(root, recorded)
        self.shell.run("jj", "workspace", "update-stale", "--quiet", cwd=root)
        landed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            "@ & ::main",
            "-T",
            "commit_id",
            cwd=root,
        ).strip()
        if landed:
            self.shell.run("jj", "new", "--quiet", cwd=root)
        for path, content in edited.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
        for path in deleted:
            path.unlink(missing_ok=True)
        self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root)
        carried = ", ".join(str(path.relative_to(root)) for path in [*edited, *deleted])
        self.output.warning(f"land: updated stale {name}, carrying {carried or 'nothing'}")

    def deleted(self, root: Path, recorded: str) -> list[Path]:
        """Return the files the workspace's `recorded` snapshot holds that are gone from disk."""
        held = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "file",
            "list",
            "-r",
            recorded,
            cwd=root,
        )
        return [root / line for line in held.splitlines() if line and not (root / line).exists()]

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

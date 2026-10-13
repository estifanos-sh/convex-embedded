from __future__ import annotations

from pathlib import Path
import time
from typing import TYPE_CHECKING

from tool.core.stance import Stance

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

    def __init__(self, shell: Shell, output: Output, line: str = "main") -> None:
        self.shell = shell
        self.output = output
        # The line the operation lands onto: a carry never rewrites it, nor main.
        self.line = line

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
        """Snapshot every other workspace; return when each snapshot began.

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

        An edit is a file written since `began` that the commit the workspace itself last checked
        out does not hold as it is on disk, and a deletion a file that commit holds and disk lacks:
        a file the workspace's own operations wrote is that commit's, never an edit. Each is
        carried across the update, and a file the commit never held only when the update removed
        or changed it, so an ignored file, which no update touches, is never carried. Edits are
        carried onto a change of their own when the update leaves the workspace on a commit main
        or the line holds, so a carry never rewrites either.
        """
        if not self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root, check=False):
            return
        base = self.checked(root)
        if base is None:
            self.output.warning(f"land: {name} is stale and names no checkout; left as it is")
            return
        tracked = self.tracked(root, base)
        edited = {path: path.read_bytes() for path in self.edited(root, base, tracked, began)}
        held = set(tracked)
        written = {
            path: path.read_bytes() for path in self.written(root, began) if path not in held
        }
        deleted = [path for path in tracked if not path.exists()]
        self.shell.run("jj", "workspace", "update-stale", "--quiet", cwd=root)
        landed = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "log",
            "--no-graph",
            "-r",
            f"@ & ::(main | {self.line})",
            "-T",
            "commit_id",
            cwd=root,
        ).strip()
        if landed:
            self.shell.run("jj", "new", "--quiet", cwd=root)
        edited |= {
            path: content
            for path, content in written.items()
            if not path.is_file() or path.read_bytes() != content
        }
        for path, content in edited.items():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(content)
        for path in deleted:
            path.unlink(missing_ok=True)
        self.shell.run("jj", "util", "snapshot", "--quiet", cwd=root)
        carried = ", ".join(str(path.relative_to(root)) for path in [*edited, *deleted])
        self.output.warning(f"land: updated stale {name}, carrying {carried or 'nothing'}")

    def checked(self, root: Path) -> str | None:
        """Return the commit the workspace last checked out, by the operation its record names."""
        stance = Stance.decode((root / ".jj/working_copy/checkout").read_bytes())
        if stance is None:
            return None
        commit = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "--at-op",
            stance.operation,
            "log",
            "--no-graph",
            "-r",
            f"{stance.workspace}@",
            "-T",
            "commit_id",
            cwd=root,
            check=False,
        ).strip()
        return commit or None

    def tracked(self, root: Path, commit: str) -> list[Path]:
        """Return every file `commit` holds, as paths under `root`."""
        held = self.shell.read(
            "jj",
            "--ignore-working-copy",
            "file",
            "list",
            "-r",
            commit,
            cwd=root,
        )
        return [root / line for line in held.splitlines() if line]

    def edited(self, root: Path, base: str, tracked: list[Path], since: float) -> list[Path]:
        """Return the tracked files written since `since` whose content differs from `base`'s."""
        found: list[Path] = []
        for path in tracked:
            if not path.is_file() or path.stat().st_mtime < since:
                continue
            held = self.shell.raw(
                "jj",
                "--ignore-working-copy",
                "file",
                "show",
                "-r",
                base,
                "--",
                f"root:{path.relative_to(root)}",
                cwd=root,
            )
            if held != path.read_bytes():
                found.append(path)
        return found

    def written(self, root: Path, since: float) -> list[Path]:
        """Return the files under `root` written since `since`, outside the trees no edit is in."""
        found: list[Path] = []
        for directory, folders, files in root.walk():
            folders[:] = [folder for folder in folders if folder not in self.SKIP]
            for name in files:
                path = directory / name
                if path.is_file() and path.stat().st_mtime >= since:
                    found.append(path)
        return found

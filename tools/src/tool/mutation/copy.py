import contextlib
from dataclasses import dataclass
from pathlib import Path
import shutil
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from collections.abc import Iterator

    from tool.core.workspace import Workspace
    from tool.mutation.mutant import Mutant


@dataclass(frozen=True, slots=True)
class Copy:
    """A tree a TypeScript mutant is judged in, never the checkout itself.

    It mirrors the checkout outside it: the package's sources, tests and configuration are copied,
    so a mutant rewrites only the copy, and everything else (other packages, demos, crates, every
    `node_modules`, the built `dist` the tests load the native addon from) is a link to the
    checkout's own, which the copy only reads.
    """

    root: Path

    PACKAGE: ClassVar[str] = "packages/embedded"
    # The package's own entries a mutant can never touch, linked rather than copied.
    LINKED: ClassVar[frozenset[str]] = frozenset({"node_modules", "dist"})
    # Checkout entries nothing the Node lanes read: version control and build output.
    SKIPPED: ClassVar[frozenset[str]] = frozenset({".jj", ".git", "target"})

    @classmethod
    def open(cls, workspace: Workspace) -> Copy:
        root = workspace.private("mutants-")
        source = workspace.root
        for entry in source.iterdir():
            if entry.name not in {*cls.SKIPPED, "packages"}:
                (root / entry.name).symlink_to(entry)
        (root / "packages").mkdir()
        for entry in (source / "packages").iterdir():
            if entry.name != Path(cls.PACKAGE).name:
                (root / "packages" / entry.name).symlink_to(entry)
        package = root / cls.PACKAGE
        package.mkdir()
        for entry in (source / cls.PACKAGE).iterdir():
            if entry.name in cls.LINKED:
                (package / entry.name).symlink_to(entry)
            elif entry.is_dir():
                shutil.copytree(entry, package / entry.name, symlinks=True)
            else:
                shutil.copy2(entry, package / entry.name)
        return cls(root)

    @property
    def package(self) -> Path:
        return self.root / self.PACKAGE

    @contextlib.contextmanager
    def mutated(self, mutant: Mutant) -> Iterator[Path]:
        """Hold `mutant` written into the copy, and the original back afterwards."""
        path = self.root / mutant.path
        original = path.read_bytes()
        path.write_bytes(mutant.apply(original))
        try:
            yield path
        finally:
            path.write_bytes(original)

    def close(self) -> None:
        shutil.rmtree(self.root, ignore_errors=True)

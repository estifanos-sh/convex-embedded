import io
from pathlib import PurePosixPath
import tarfile
from typing import ClassVar


class Archive:
    """A published package's tarball (an npm `.tgz`, a `.crate`), read for its changelog."""

    # A changelog sits at the top of the package's one folder (`package/`, `name-1.0.0/`).
    DEPTH: ClassVar[int] = 2
    NAMES: ClassVar[frozenset[str]] = frozenset(
        {"changelog.md", "changes.md", "history.md", "releases.md", "release-notes.md"},
    )

    def __init__(self, data: bytes) -> None:
        self.data = data

    def changelog(self) -> str | None:
        """Return the changelog at the package's top level, or `None` when it ships none."""
        try:
            with tarfile.open(fileobj=io.BytesIO(self.data), mode="r:gz") as tar:
                found = sorted(
                    (
                        member
                        for member in tar.getmembers()
                        if member.isfile()
                        and len(PurePosixPath(member.name).parts) <= self.DEPTH
                        and PurePosixPath(member.name).name.casefold() in self.NAMES
                    ),
                    key=lambda member: member.name,
                )
                read = tar.extractfile(found[0]) if found else None
                return None if read is None else read.read().decode(errors="replace")
        except tarfile.TarError, OSError, EOFError:
            return None

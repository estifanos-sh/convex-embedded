from dataclasses import dataclass
import hashlib
import re
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Fingerprint:
    """Content hashes of the tracked files under given prefixes, for skipping unchanged work."""

    root: Path
    files: tuple[str, ...]
    # Generated contract IDs rotate whenever a declaration anywhere changes, and the contract step
    # checks them; masked, a TypeScript-only change leaves every Rust test step's key alone. An
    # artifact compiles the ID in, so its key reads them unmasked.
    MASKED: ClassVar[dict[str, re.Pattern[bytes]]] = {
        "crates/storage/src/contract.rs": re.compile(rb"sha256:[0-9a-f]+"),
    }

    @classmethod
    def open(cls, shell: Shell, root: Path) -> Fingerprint:
        listed = shell.at(root).read("jj", "file", "list", "--no-pager")
        return cls(root, tuple(sorted(line for line in listed.splitlines() if line)))

    def of(
        self,
        *prefixes: str,
        masked: bool = True,
        without: re.Pattern[str] | None = None,
    ) -> str:
        """Hash every tracked file whose path starts with one of `prefixes` (all files if none).

        A path `without` matches is left out.
        """
        digest = hashlib.sha256()
        for path in self.files:
            if prefixes and not path.startswith(prefixes):
                continue
            if without is not None and without.match(path):
                continue
            digest.update(path.encode())
            digest.update(b"\0")
            file = self.root / path
            content = file.read_bytes() if file.is_file() else b""
            mask = self.MASKED.get(path) if masked else None
            digest.update(content if mask is None else mask.sub(b"sha256:", content))
            digest.update(b"\0")
        return digest.hexdigest()

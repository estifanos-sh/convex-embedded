from dataclasses import dataclass
import gzip
import hashlib
from types import MappingProxyType
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Traces:
    """The editing traces the merge race replays, fetched once at a pinned commit and verified.

    They are `josephg/editing-traces`' sequential traces: `automerge-paper` is Martin Kleppmann's
    trace from `automerge/automerge-perf` (MIT), and `rustcode`, `sveltecomponent` and
    `seph-blog1` are Joseph Gentle's (CC BY 4.0). The race only reads them, so none is
    redistributed; each is kept decompressed in the checkout's own `target/tool`.
    """

    COMMIT: ClassVar[str] = "762fa6c51605c88a05ebe5c4b9d4540caca30b97"
    SOURCE: ClassVar[str] = (
        "https://raw.githubusercontent.com/josephg/editing-traces/{commit}/sequential_traces/{name}"
        ".json.gz"
    )
    # The sha256 of each compressed trace at `COMMIT`.
    DIGESTS: ClassVar[MappingProxyType[str, str]] = MappingProxyType(
        {
            "automerge-paper": "42c0ff1720c0cad77077e190e36135c9cab9f7bbc266351c0a7fe4981c6a1546",
            "seph-blog1": "43b5d326ca8c9094cd94e28ab66cd2f3073ce2893db959a0388c53f0aed8156d",
            "rustcode": "a13d472b5641dcad18d52882eff8c2d68ecbc27aa0f1e5a17eeb42f0f3130f38",
            "sveltecomponent": "0393353a1ff0281f4a2adad080b0843bffa7988f9a4869ed04faf0984f78a234",
        },
    )

    directory: Path
    paths: tuple[Path, ...]

    @classmethod
    def open(cls, shell: Shell, directory: Path, names: tuple[str, ...]) -> Traces:
        """Return the named traces decompressed in `directory`, fetching those it lacks."""
        unknown = [name for name in names if name not in cls.DIGESTS]
        if unknown:
            raise FailureError(
                what="tool bench --race merge",
                detail=f"unknown traces {', '.join(unknown)}; one of {', '.join(cls.DIGESTS)}",
            )
        directory.mkdir(parents=True, exist_ok=True)
        paths = tuple(cls.fetch(shell, directory, name) for name in names)
        return cls(directory, paths)

    @classmethod
    def fetch(cls, shell: Shell, directory: Path, name: str) -> Path:
        """Return trace `name` decompressed, fetching and verifying it unless it is already."""
        trace = directory / f"{name}.json"
        if trace.exists():
            return trace
        compressed = directory / f"{name}.json.gz"
        shell.run(
            "curl",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--output",
            compressed,
            cls.SOURCE.format(commit=cls.COMMIT, name=name),
        )
        digest = hashlib.sha256(compressed.read_bytes()).hexdigest()
        if digest != cls.DIGESTS[name]:
            compressed.unlink()
            raise FailureError(
                what=f"the {name} trace",
                detail=f"its sha256 is {digest}, not the pinned {cls.DIGESTS[name]}",
            )
        trace.write_bytes(gzip.decompress(compressed.read_bytes()))
        compressed.unlink()
        return trace

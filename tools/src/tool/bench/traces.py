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
class Source:
    """Where a trace is fetched from, and the sha256 of what is fetched."""

    url: str
    digest: str

    @property
    def compressed(self) -> bool:
        return self.url.endswith(".gz")


@dataclass(frozen=True, slots=True)
class Traces:
    """The editing traces the merge race replays, fetched once at a pinned commit and verified.

    The sequential traces are `josephg/editing-traces`': `automerge-paper` is Martin Kleppmann's
    trace from `automerge/automerge-perf` (MIT), and `rustcode`, `sveltecomponent` and
    `seph-blog1` are Joseph Gentle's (CC BY 4.0). The concurrent ones are Eg-walker's evaluation
    traces (`josephg/egwalker-paper` `datasets/`, Gentle & Kleppmann, EuroSys 2025): `C1` and `C2`
    are `friendsforever` and `clownschool` (CC BY 4.0) repeated, and `A1` and `A2` the histories
    `dt git-import` made of a Node.js and a Git source file. The race only reads them, so none is
    redistributed; each is kept decompressed in the checkout's own `target/tool`.
    """

    SEQUENTIAL: ClassVar[str] = (
        "https://raw.githubusercontent.com/josephg/editing-traces/"
        "762fa6c51605c88a05ebe5c4b9d4540caca30b97/sequential_traces/{name}.json.gz"
    )
    CONCURRENT: ClassVar[str] = (
        "https://raw.githubusercontent.com/josephg/egwalker-paper/"
        "4d9bef55e4f2e3b3b8b0efe8f91cd35d34ed35a8/datasets/{name}.json"
    )
    SOURCES: ClassVar[MappingProxyType[str, Source]] = MappingProxyType(
        {
            "automerge-paper": Source(
                SEQUENTIAL.format(name="automerge-paper"),
                "42c0ff1720c0cad77077e190e36135c9cab9f7bbc266351c0a7fe4981c6a1546",
            ),
            "seph-blog1": Source(
                SEQUENTIAL.format(name="seph-blog1"),
                "43b5d326ca8c9094cd94e28ab66cd2f3073ce2893db959a0388c53f0aed8156d",
            ),
            "rustcode": Source(
                SEQUENTIAL.format(name="rustcode"),
                "a13d472b5641dcad18d52882eff8c2d68ecbc27aa0f1e5a17eeb42f0f3130f38",
            ),
            "sveltecomponent": Source(
                SEQUENTIAL.format(name="sveltecomponent"),
                "0393353a1ff0281f4a2adad080b0843bffa7988f9a4869ed04faf0984f78a234",
            ),
            "C1": Source(
                CONCURRENT.format(name="C1"),
                "24379137d793e9860f5252e0a513732ff222292c7c2b77d22d7816f62b5c01de",
            ),
            "C2": Source(
                CONCURRENT.format(name="C2"),
                "130f86013d72b558571d0a41edd9d56024a04b47311210dabeca99217b608154",
            ),
            "A1": Source(
                CONCURRENT.format(name="A1"),
                "de81b07d1a15cd8f8be32ca5ae78d308969b37f29db688b1746cc0561333bf19",
            ),
            "A2": Source(
                CONCURRENT.format(name="A2"),
                "d81efb97c3316c0b8d9555f26be2fcbe57e70f36b2e5fd38256e636a747bfba0",
            ),
        },
    )

    directory: Path
    paths: tuple[Path, ...]

    @classmethod
    def open(cls, shell: Shell, directory: Path, names: tuple[str, ...]) -> Traces:
        """Return the named traces decompressed in `directory`, fetching those it lacks."""
        unknown = [name for name in names if name not in cls.SOURCES]
        if unknown:
            raise FailureError(
                what="tool bench --race merge",
                detail=f"unknown traces {', '.join(unknown)}; one of {', '.join(cls.SOURCES)}",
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
        source = cls.SOURCES[name]
        fetched = directory / f"{name}.fetched"
        shell.run(
            "curl",
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--output",
            fetched,
            source.url,
        )
        digest = hashlib.sha256(fetched.read_bytes()).hexdigest()
        if digest != source.digest:
            fetched.unlink()
            raise FailureError(
                what=f"the {name} trace",
                detail=f"its sha256 is {digest}, not the pinned {source.digest}",
            )
        data = fetched.read_bytes()
        trace.write_bytes(gzip.decompress(data) if source.compressed else data)
        fetched.unlink()
        return trace

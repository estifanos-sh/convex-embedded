"""The Node addon's code by crate, module and function, read from a build that keeps its symbols."""

import re
import sys
from typing import TYPE_CHECKING, Any, ClassVar

from tool.commands.build import Build
from tool.core.budget import Budget
from tool.core.error import FailureError
from tool.size.breakdown import Breakdown
from tool.size.symbol import Symbol

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Native:
    """The shipped profile's addon with symbols kept, sized by `nm`.

    cargo-bloat cannot read it: it builds through `cargo build`, refuses a library whose crate
    types include `rlib`, and beside one cargo drops the profile's fat LTO. This builds the
    addon as `tool build` does, so its functions are the shipped addon's. Mach-O records no
    symbol sizes, so there a function's size is the distance to the next symbol in `__text`.
    """

    # The shipped profile strips symbols, which leaves nothing to attribute.
    ENV: ClassVar[dict[str, str]] = {"CARGO_PROFILE_RELEASE_NATIVE_STRIP": "none"}
    PROFILE: ClassVar[str] = "release-native"
    LINE: ClassVar[re.Pattern[str]] = re.compile(r"^([0-9a-f]+) (?:([0-9a-f]+) )?[tT] (.+)$")
    # A legacy-mangled name ends in its hash, which v0 names and twiggy's do not.
    HASH: ClassVar[re.Pattern[str]] = re.compile(r"::h[0-9a-f]{16}$")

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def read(self) -> dict[str, Any]:
        library = self.build()
        functions = self.symbols(library)
        return {"tool": "nm", "file": library.stat().st_size, **Breakdown(functions).read()}

    def build(self) -> Path:
        target = self.workspace.target_dir / "names"
        log = self.workspace.scratch / "size/native.log"
        log.parent.mkdir(parents=True, exist_ok=True)
        with Budget.open(self.shell.env).jobserver.acquire(self.shell, "native size") as built:
            built.logged(log).run(
                "cargo",
                "rustc",
                "-p",
                "node",
                *Build.LIBRARY,
                "cdylib",
                "--profile",
                self.PROFILE,
                "--locked",
                env={**self.ENV, "CARGO_TARGET_DIR": str(target)},
            )
        library = target / self.PROFILE / Build.LIBRARIES.get(sys.platform, "libnode.so")
        if not library.exists():
            raise FailureError(what="native size build", detail=f"produced nothing at {library}")
        return library

    def symbols(self, library: Path) -> tuple[Symbol, ...]:
        if sys.platform == "darwin":
            listed = self.shell.read(
                "nm", "--defined-only", "--numeric-sort", "--demangle", "-s", "__TEXT", "__text",
                library,
            )  # fmt: skip
        else:
            listed = self.shell.read(
                "nm", "--defined-only", "--numeric-sort", "--demangle", "--print-size", library,
            )  # fmt: skip
        return self.parse(listed)

    @classmethod
    def parse(cls, listed: str) -> tuple[Symbol, ...]:
        """Return each text symbol of an `nm --numeric-sort` listing with its size.

        A listing without sizes (Mach-O) sizes each symbol to the next one's address, so the last
        symbol, whose end the listing does not say, is left out.
        """
        rows = [match.groups() for line in listed.splitlines() if (match := cls.LINE.match(line))]
        symbols = []
        for index, (address, size, name) in enumerate(rows):
            if size is not None:
                length = int(size, 16)
            elif index + 1 < len(rows):
                length = int(rows[index + 1][0], 16) - int(address, 16)
            else:
                continue
            if length:
                symbols.append(Symbol(cls.HASH.sub("", name.removeprefix("_")), length))
        return tuple(symbols)

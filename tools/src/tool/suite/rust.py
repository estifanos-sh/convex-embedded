from dataclasses import replace
import re
import shutil
from typing import TYPE_CHECKING

from tool.commands.mutants import Mutants
from tool.core.error import FailureError
from tool.core.meter import Meter

if TYPE_CHECKING:
    from collections.abc import Iterable

    from tool.core.shell import Shell
    from tool.core.tally import Tally
    from tool.core.workspace import Workspace


class Rust:
    """The Rust tests under nextest, or the release-profile cost gates.

    Either runs under a private TMPDIR that it must leave empty.
    """

    SELECTION = ("--workspace", "--all-features", "--locked")
    # Each crate's release-only gates: `bench`, and the `cost` gates a debug build ignores.
    COST = ("bench", "cost")
    WHOLE = frozenset({"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"})
    LISTED = 20

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def run(self, extra: list[str], *, changed: bool, cost: bool) -> Tally | None:
        """Run the tests; return what nextest ran, or `None` when nothing (or cargo test) ran."""
        if cost:
            gates = [arg for gate in self.COST for arg in ("--test", gate)]
            # The cost gates count process-wide work and allocations, so they run one at a time,
            # as nextest's threads-required runs them; past the harness's own `--` the caller's
            # arguments still reach the test binaries.
            harness = (
                [*extra, "--test-threads=1"]
                if "--" in extra
                else [*extra, "--", "--test-threads=1"]
            )
            self.hygienic(["cargo", "test", "--release", *self.SELECTION, *gates], harness)
            return None
        affected = None
        if changed:
            affected = self.affected()
            if affected is None:
                self.shell.say("No Rust crate changed in the working-copy change.")
                return None
            self.shell.say(f"nextest filter: {affected}")
        command = ["cargo", "nextest", "run", *self.SELECTION]
        return self.hygienic(command, self.select(extra, affected))

    @classmethod
    def select(cls, extra: list[str], affected: str | None = None) -> list[str]:
        """Fold every `-p <crate>` and `-E <filterset>` in `extra` into one filterset.

        Narrowing the build by package unifies other features, so every crate below it rebuilds,
        and the next full run rebuilds them back; a package is a filter over one workspace build
        instead. nextest runs a test any one `-E` matches, so a package filter passed beside the
        caller's would widen it: one expression intersects them. Name filters stay positional,
        where nextest intersects them with the filterset.
        """
        rest: list[str] = []
        names: list[str] = []
        filters: list[str] = []
        args = iter(extra)
        for arg in args:
            if arg == "--":
                rest += [arg, *args]
            elif arg in {"-p", "--package"}:
                names.append(next(args, ""))
            elif arg.startswith("--package="):
                names.append(arg.removeprefix("--package="))
            elif arg in {"-E", "--filterset"}:
                filters.append(next(args, ""))
            elif arg.startswith("--filterset="):
                filters.append(arg.removeprefix("--filterset="))
            else:
                rest.append(arg)
        packages = " | ".join(f"package({name})" for name in names if name)
        filters = [term for term in filters if term]
        union = (
            " | ".join(f"({term})" for term in filters) if len(filters) > 1 else "".join(filters)
        )
        terms = [term for term in (affected or "", packages, union) if term]
        if not terms:
            return rest
        expression = " & ".join(f"({term})" for term in terms) if len(terms) > 1 else terms[0]
        return ["-E", expression, *rest]

    def affected(self, paths: Iterable[str] | None = None) -> str | None:
        """Return a nextest filter over the changed crates and every crate depending on them.

        The change is `paths`, else this checkout's working-copy change.
        """
        root = self.workspace.root
        crates: set[str] = set()
        if paths is None:
            patch = Mutants(self.workspace, self.shell, self.shell.output).change().read_text()
            paths = re.findall(r"^diff --git a/\S+ b/(\S+)$", patch, re.MULTILINE)
        # cargo-fuzz keeps `crates/fuzz` out of the workspace, so nextest cannot name it.
        members = set(re.findall(r'"crates/([^"]+)"', (root / "Cargo.toml").read_text()))
        for path in paths:
            if (match := re.match(r"^crates/([^/]+)/", path)) and match.group(1) in members:
                manifest = (root / "crates" / match.group(1) / "Cargo.toml").read_text()
                if name := re.search(r'^name\s*=\s*"([^"]+)"', manifest, re.MULTILINE):
                    crates.add(name.group(1))
                    continue
            if path in self.WHOLE:
                return "all()"
        return " | ".join(f"rdeps({crate})" for crate in sorted(crates)) or None

    def hygienic(self, command: list[str], extra: list[str]) -> Tally | None:
        """Run `command` under a private TMPDIR; fail if it leaves anything there.

        Return what a nextest run executed, failures included; a failing `cargo test` raises.
        """
        # The build runs under the usual TMPDIR first: compiler temporaries are not the tests'.
        self.shell.run(*command, "--no-run", *extra)
        root = self.workspace.private("convex-embedded-hygiene-")
        meter = Meter("nextest") if "nextest" in command else None
        try:
            code = self.shell.run(
                *command,
                *extra,
                env={"TMPDIR": str(root)},
                check=False,
                meter=meter,
            )
            left = sorted(entry.name for entry in root.iterdir())
        finally:
            shutil.rmtree(root, ignore_errors=True)
        if left:
            listed = "\n".join(left[: self.LISTED])
            raise FailureError(
                what="tests",
                detail=f"left {len(left)} entries in TMPDIR:\n{listed}",
            )
        if meter is not None and meter.tests:
            tally = meter.tally
            return tally if code == 0 or tally.failed else replace(tally, errors=1)
        if code != 0:
            raise FailureError(what="cargo", code=code)
        return None

import re
import shutil
from typing import TYPE_CHECKING

from tool.commands.mutants import Mutants
from tool.core.error import FailureError

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Rust:
    """The Rust tests under nextest, or the release-profile cost gates.

    Either runs under a private TMPDIR that it must leave empty.
    """

    SELECTION = ("--workspace", "--all-features", "--locked")
    COST = ("bench",)
    WHOLE = frozenset({"Cargo.toml", "Cargo.lock", "rust-toolchain.toml"})
    LISTED = 20

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    def run(self, extra: list[str], *, changed: bool, cost: bool) -> None:
        if cost:
            gates = [arg for gate in self.COST for arg in ("--test", gate)]
            self.hygienic(["cargo", "test", "--release", *self.SELECTION, *gates], extra)
            return
        selected: list[str] = []
        if changed:
            affected = self.affected()
            if affected is None:
                self.shell.say("No Rust crate changed in the working-copy change.")
                return
            self.shell.say(f"nextest filter: {affected}")
            selected = ["-E", affected]
        extra, packages = self.packages(extra)
        if packages:
            selected = ["-E", " | ".join(f"package({name})" for name in packages)]
        self.hygienic(["cargo", "nextest", "run", *self.SELECTION, *selected], extra)

    @classmethod
    def packages(cls, extra: list[str]) -> tuple[list[str], list[str]]:
        """Turn `-p <crate>` into a filter over one workspace build.

        Narrowing the build by package unifies other features, so every crate below it rebuilds,
        and the next full run rebuilds them back.
        """
        rest: list[str] = []
        names: list[str] = []
        args = iter(extra)
        for arg in args:
            if arg in {"-p", "--package"}:
                names.append(next(args, ""))
            elif arg.startswith("--package="):
                names.append(arg.removeprefix("--package="))
            else:
                rest.append(arg)
        return rest, [name for name in names if name]

    def affected(self) -> str | None:
        """Return a nextest filter over the changed crates and every crate depending on them."""
        root = self.workspace.root
        crates: set[str] = set()
        patch = Mutants(self.workspace, self.shell, self.shell.output).change().read_text()
        # cargo-fuzz keeps `crates/fuzz` out of the workspace, so nextest cannot name it.
        members = set(re.findall(r'"crates/([^"]+)"', (root / "Cargo.toml").read_text()))
        for path in re.findall(r"^diff --git a/\S+ b/(\S+)$", patch, re.MULTILINE):
            if (match := re.match(r"^crates/([^/]+)/", path)) and match.group(1) in members:
                manifest = (root / "crates" / match.group(1) / "Cargo.toml").read_text()
                if name := re.search(r'^name\s*=\s*"([^"]+)"', manifest, re.MULTILINE):
                    crates.add(name.group(1))
                    continue
            # turso_core is excluded from the workspace, so nextest can name only its dependents.
            if path.startswith("vendor/turso-core/"):
                crates.add("storage")
            elif path in self.WHOLE:
                return "all()"
        return " | ".join(f"rdeps({crate})" for crate in sorted(crates)) or None

    def hygienic(self, command: list[str], extra: list[str]) -> None:
        """Run `command` under a private TMPDIR; fail if it fails or leaves anything there."""
        # The build runs under the usual TMPDIR first: compiler temporaries are not the tests'.
        self.shell.run(*command, "--no-run", *extra)
        root = self.workspace.private("convex-embedded-hygiene-")
        try:
            code = self.shell.run(*command, *extra, env={"TMPDIR": str(root)}, check=False)
            left = sorted(entry.name for entry in root.iterdir())
        finally:
            shutil.rmtree(root, ignore_errors=True)
        if left:
            listed = "\n".join(left[: self.LISTED])
            raise FailureError(
                what="tests",
                detail=f"left {len(left)} entries in TMPDIR:\n{listed}",
            )
        self.shell.say("tests left no entries in TMPDIR")
        if code != 0:
            raise FailureError(what="cargo", code=code)

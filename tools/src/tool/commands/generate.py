import hashlib
import json
import os
from pathlib import Path
import re
from typing import TYPE_CHECKING, ClassVar

from tool.contract.contract import Contract
from tool.core.backend import Backend
from tool.core.command import Command
from tool.core.fingerprint import Fingerprint

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Generate(Command):
    name = "generate"
    summary = "Regenerate contracts and component API, rebuild dist."
    panel = "Build"
    examples = (("tool generate", "after any change to package source"),)

    # The component's functions import the package's own modules, so any source can change its API.
    SOURCES = ("packages/embedded/src/", "packages/embedded/package.json")
    GENERATED: ClassVar[re.Pattern[str]] = re.compile(r".*/_generated/")
    APPLICATIONS_SCRIPT: ClassVar[Path] = Path(__file__).parents[1] / "node/generated.mts"
    # Each application with a checked-in `embedded.generated.ts`, laid out as its build's plugin
    # lays it out: its root, Convex directory, device-only directory and schema module.
    APPLICATIONS: ClassVar[tuple[tuple[str, str, str, str], ...]] = (
        ("demos/browser/vite", "demos/app/convex", "demos/app/local", "demos/app/convex/schema.ts"),
        (
            "demos/quickstart",
            "demos/quickstart/convex",
            "demos/quickstart/local",
            "demos/quickstart/convex/schema.ts",
        ),
        (
            "packages/embedded",
            "packages/embedded/bench/linear/convex",
            "packages/embedded/bench/linear/local",
            "packages/embedded/bench/linear/convex/schema.ts",
        ),
    )

    # What the regeneration a stack runs rewrites beside `generate` itself: the lockfiles, which
    # `pnpm install` and `cargo metadata` settle (`Conflicts.regenerate`).
    LOCKS: ClassVar[frozenset[str]] = frozenset({"Cargo.lock", "pnpm-lock.yaml"})

    @classmethod
    def writes(cls, path: str) -> bool:
        """Whether `generate` (or the lock settling beside it) writes `path`, a checkout path.

        That is every contract output, the component API Convex codegen writes, and each
        application's `embedded.generated.ts` and `embeddedSearch.ts`.
        """
        applications = {
            f"{convex}/{module}"
            for _, convex, _, _ in cls.APPLICATIONS
            for module in ("embedded.generated.ts", "embeddedSearch.ts")
        }
        component = "packages/embedded/src/component/_generated/"
        return (
            path in Contract.paths()
            or path in applications
            or path in cls.LOCKS
            or path.startswith(component)
        )

    @Command.line
    def run(self) -> None:
        rewritten = self.write()
        root = self.workspace.root
        self.output.result(
            "contracts unchanged"
            if not rewritten
            else "rewrote " + ", ".join(str(path.relative_to(root)) for path in rewritten),
        )

    def write(self) -> list[Path]:
        """Regenerate the contracts and the component API, then rebuild `dist`.

        Return the generated contract outputs that drifted from their sources.
        """
        return self.rewrite(self.shell)

    def api(self, shell: Shell) -> bool:
        """Regenerate the component API unless its inputs match the last run's; say which."""
        workspace = self.workspace
        key = self.inputs(shell)
        record = workspace.scratch / "generate/codegen.key"
        generated = workspace.package / "src/component/_generated"
        if generated.is_dir() and record.is_file() and record.read_text() == key:
            skipped = shell.output.start("convex codegen")
            skipped.update("component unchanged")
            skipped.done(ok=True)
            return False
        self.component(shell)
        record.parent.mkdir(parents=True, exist_ok=True)
        record.write_text(key)
        return True

    def inputs(self, shell: Shell) -> str:
        """Fingerprint what component codegen reads: the package's sources and the CLI."""
        workspace = self.workspace
        component = Fingerprint.open(shell, workspace.root).of(
            *self.SOURCES,
            without=self.GENERATED,
        )
        cli = workspace.package / "node_modules/convex/package.json"
        version = cli.read_text() if cli.is_file() else ""
        return hashlib.sha256(f"{component}\0{version}".encode()).hexdigest()

    def component(self, shell: Shell) -> None:
        """Regenerate the component API against a private backend of its own, on free ports.

        Codegen pushes a synthetic app for analysis; a backend of its own never contends for a
        fixed port with another checkout's or another project's, and never reaches a cloud one.
        """
        workspace = self.workspace
        with Backend.open(workspace, shell, f"codegen-{os.getpid()}") as backend:
            shell.run(
                workspace.bin("convex"),
                "codegen",
                "--component-dir",
                "src/component",
                "--typecheck",
                "disable",
                cwd=workspace.package,
                env=backend.env,
            )

    def rewrite(self, shell: Shell) -> list[Path]:
        workspace = self.workspace
        staged = Contract.stage(workspace, shell)
        [generated] = Contract.open(workspace, shell)
        rewritten = sorted({*staged, *generated.write(workspace, shell)})
        self.api(shell)
        # `build:ts` is `vp pack` as a cached Vite Task, so an unchanged package skips the rebuild.
        shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)
        rewritten.extend(self.applications(shell))
        # `convex dev` resolves the component through `dist/` and rebundles only when its config
        # changes, so a running one picks the rebuild up from this touch.
        (workspace.root / "demos/app/convex/convex.config.ts").touch()
        return rewritten

    def applications(self, shell: Shell) -> list[Path]:
        """Write every application's embedded contract through the built bundler; say which moved.

        Each is written as its own build writes it, so no contract waits on a bench or demo build to
        stay current.
        """
        root = self.workspace.root
        contracts = [
            root / convex / module
            for _, convex, _, _ in self.APPLICATIONS
            for module in ("embedded.generated.ts", "embeddedSearch.ts")
        ]
        before = [path.read_bytes() if path.is_file() else None for path in contracts]
        applications = [
            {
                "root": str(root / app),
                "convexDir": str(root / convex),
                "local": [str(root / local)],
                "schema": str(root / schema),
            }
            for app, convex, local, schema in self.APPLICATIONS
        ]
        shell.run("node", self.APPLICATIONS_SCRIPT, json.dumps(applications), cwd=root)
        return [
            path
            for path, held in zip(contracts, before, strict=True)
            if not path.is_file() or path.read_bytes() != held
        ]

import hashlib
import os
import re
from typing import TYPE_CHECKING, ClassVar

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import InvalidError
from tool.core.fingerprint import Fingerprint
from tool.core.lock import Lock
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell


class Generate(Command):
    name = "generate"
    summary = "Regenerate contracts and component API, rebuild dist."
    panel = "Build"
    examples = (("tool generate", "after any change to package source"),)

    # A local deployment's name; the CLI names one it creates for an agent `anonymous-agent`.
    LOCAL = "anonymous:"
    # What `convex dev` writes into a package that lacks it; the package keeps none of it.
    SCAFFOLD = ("convex/tsconfig.json",)
    # The component's functions import the package's own modules, so any source can change its API.
    SOURCES = ("packages/embedded/src/", "packages/embedded/package.json")
    GENERATED: ClassVar[re.Pattern[str]] = re.compile(r".*/_generated/")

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
        with Dist.open(self.workspace).write(self.shell, "generate") as shell:
            return self.rewrite(shell)

    def local(self, shell: Shell) -> None:
        """Create this checkout's local deployment the first time codegen needs it."""
        package = self.workspace.package
        if (package / ".convex/local").is_dir():
            return
        present = {name for name in self.SCAFFOLD if (package / name).exists()}
        shell.run(
            self.workspace.bin("convex"),
            "dev",
            "--once",
            "--typecheck",
            "disable",
            cwd=package,
            env={"CONVEX_DEPLOYMENT": None, "CONVEX_AGENT_MODE": "anonymous"},
        )
        for name in self.SCAFFOLD:
            if name not in present:
                (package / name).unlink(missing_ok=True)

    def deployment(self) -> str:
        """Return the package's local deployment; codegen never reaches a cloud one."""
        named = Workspace.dotenv(self.workspace.package / ".env.local").get("CONVEX_DEPLOYMENT", "")
        if not named.startswith(self.LOCAL):
            raise InvalidError(
                what="packages/embedded/.env.local CONVEX_DEPLOYMENT",
                expected="a local anonymous: deployment",
                received=named or "nothing",
            )
        return named

    def codegen(self, shell: Shell, path: Path) -> Lock:
        """Take the machine's codegen lock, showing which lane holds it while it waits."""
        lock = Lock.open(path, block=False)
        if lock is None:
            holder = Lock.holder(path) or {}
            lane = holder.get("lane", "another lane")
            with shell.waiting(f"codegen waits for {lane} (pid {holder.get('pid', '?')})"):
                lock = Lock.open(path)
        lock.write({"lane": self.workspace.root.name, "pid": os.getpid()})
        return lock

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
        """Regenerate the component API against this checkout's local deployment."""
        workspace = self.workspace
        lock = self.codegen(shell, Budget.open(shell.env).directory / "codegen.lock")
        try:
            self.local(shell)
            shell.run(
                workspace.bin("convex"),
                "codegen",
                "--component-dir",
                "src/component",
                "--typecheck",
                "disable",
                cwd=workspace.package,
                env={"CONVEX_DEPLOYMENT": self.deployment()},
            )
        finally:
            lock.close()

    def rewrite(self, shell: Shell) -> list[Path]:
        workspace = self.workspace
        staged = Contract.stage(workspace, shell)
        [generated] = Contract.open(workspace, shell)
        rewritten = sorted({*staged, *generated.write(workspace, shell)})
        # Component codegen pushes a synthetic app to a deployment for analysis. It goes to this
        # checkout's own local anonymous backend, never the shared cloud deployment; the backends
        # of every checkout listen on one port, so they take it in turn.
        self.api(shell)
        # `build:ts` is `vp pack` as a cached Vite Task, so an unchanged package skips the rebuild.
        shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)
        # `convex dev` resolves the component through `dist/` and rebundles only when its config
        # changes, so a running one picks the rebuild up from this touch.
        (workspace.root / "demos/app/convex/convex.config.ts").touch()
        return rewritten

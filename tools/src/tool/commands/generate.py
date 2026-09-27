import os
from typing import TYPE_CHECKING, override

from tool.contract.contract import Contract
from tool.core.budget import Budget
from tool.core.command import Command
from tool.core.dist import Dist
from tool.core.error import InvalidError
from tool.core.lock import Lock
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace
    from pathlib import Path

    from tool.core.shell import Shell


class Generate(Command):
    name = "generate"
    summary = (
        "Regenerate contracts and the component API, rebuild dist, and nudge a running convex dev."
    )

    # A local deployment's name; the CLI names one it creates for an agent `anonymous-agent`.
    LOCAL = "anonymous:"
    # What `convex dev` writes into a package that lacks it; the package keeps none of it.
    SCAFFOLD = ("convex/tsconfig.json",)

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None: ...

    @override
    def run(self, args: Namespace) -> None:
        self.write()

    def write(self) -> None:
        """Regenerate the contracts and the component API, then rebuild `dist`."""
        with Dist.open(self.workspace).write(self.shell, "generate") as shell:
            self.rewrite(shell)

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

    def rewrite(self, shell: Shell) -> None:
        workspace = self.workspace
        [generated] = Contract.open(workspace, shell)
        generated.write(workspace, shell)
        # Component codegen pushes a synthetic app to a deployment for analysis. It goes to this
        # checkout's own local anonymous backend, never the shared cloud deployment; the backends
        # of every checkout listen on one port, so they take it in turn.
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
        # `build:ts` is `vp pack` as a cached Vite Task, so an unchanged package skips the rebuild.
        shell.run(workspace.vp, "run", "build:ts", cwd=workspace.package)
        # `convex dev` resolves the component through `dist/` and rebundles only when its config
        # changes, so a running one picks the rebuild up from this touch.
        (workspace.root / "demos/app/convex/convex.config.ts").touch()

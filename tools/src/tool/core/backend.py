"""A private local Convex backend: a throwaway deployment no other run shares.

It runs the `convex-local-backend` binary the Convex CLI caches on two free ports, with an instance
secret and admin key of its own, so it never contends for a fixed port with another project's
backend; an app is deployed to it by `convex deploy` as a self-hosted deployment. Nothing it holds
outlives it.
"""

import contextlib
from dataclasses import dataclass
from http.client import HTTPConnection
from pathlib import Path
import secrets
import socket
import time
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError, MissingError

if TYPE_CHECKING:
    from collections.abc import Iterator

    from tool.core.shell import Process, Shell
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Backend:
    url: str
    key: str
    # Where the Convex CLI caches the backend binary, one directory per release.
    BINARIES: ClassVar[Path] = Path.home() / ".cache/convex/binaries"
    # How long a backend may take to answer once started; only a hang guard.
    STARTUP = 60.0

    @classmethod
    @contextlib.contextmanager
    def open(
        cls,
        workspace: Workspace,
        shell: Shell,
        name: str,
        app: Path | None = None,
    ) -> Iterator[Backend]:
        """Start a backend named `name`, deploy the app at `app` to it if any, stop it on exit."""
        binary = cls.binary(workspace, shell)
        secret = secrets.token_hex(32)
        key = shell.read(
            binary,
            "keygen",
            "admin-key",
            "--instance-name",
            name,
            "--instance-secret",
            secret,
        ).strip()
        cloud, site = cls.ports()
        with workspace.temporary(f"backend-{name}-") as scratch:
            process = shell.spawn(
                binary,
                "--port",
                str(cloud),
                "--site-proxy-port",
                str(site),
                "--instance-name",
                name,
                "--instance-secret",
                secret,
                "--local-storage",
                str(Path(scratch) / "storage"),
                "--disable-beacon",
                str(Path(scratch) / "db.sqlite3"),
                log=Path(scratch) / "backend.log",
            )
            try:
                cls.ready(cloud, process)
                backend = cls(f"http://127.0.0.1:{cloud}", key)
                if app is not None:
                    shell.run(
                        workspace.bin("convex"),
                        "deploy",
                        "--typecheck",
                        "disable",
                        "--yes",
                        cwd=app,
                        env=backend.env,
                    )
                yield backend
            finally:
                process.terminate()
                process.wait()

    @property
    def env(self) -> dict[str, str]:
        """What points the Convex CLI at this backend.

        The CLI reads `CONVEX_DEPLOYMENT` from `.env.local` unless the environment sets it, and
        refuses a cloud deployment beside a self-hosted URL.
        """
        return {
            "CONVEX_DEPLOYMENT": "",
            "CONVEX_SELF_HOSTED_URL": self.url,
            "CONVEX_SELF_HOSTED_ADMIN_KEY": self.key,
        }

    @classmethod
    def binary(cls, workspace: Workspace, shell: Shell) -> str:
        """Return the newest cached backend binary, having the Convex CLI download it if none."""
        if not cls.cached():
            cls.download(workspace, shell)
        found = cls.cached()
        if not found:
            raise MissingError(what=f"convex-local-backend under {cls.BINARIES}")
        return str(found[-1])

    @classmethod
    def cached(cls) -> list[Path]:
        return sorted(cls.BINARIES.glob("*/convex-local-backend"))

    @classmethod
    def download(cls, workspace: Workspace, shell: Shell) -> None:
        """Have the CLI fetch the binary: one anonymous local deployment's push, on free ports.

        It writes `convex/tsconfig.json` into a package that lacks one, which is removed again.
        """
        package = workspace.package
        scaffold = package / "convex/tsconfig.json"
        present = scaffold.exists()
        cloud, site = cls.ports()
        try:
            shell.run(
                workspace.bin("convex"),
                "dev",
                "--once",
                "--typecheck",
                "disable",
                "--local-cloud-port",
                str(cloud),
                "--local-site-port",
                str(site),
                cwd=package,
                env={"CONVEX_DEPLOYMENT": None, "CONVEX_AGENT_MODE": "anonymous"},
            )
        finally:
            if not present:
                scaffold.unlink(missing_ok=True)

    @staticmethod
    def ports() -> tuple[int, int]:
        """Return two ports free now, for the backend's API and its HTTP actions."""
        with socket.socket() as first, socket.socket() as second:
            first.bind(("127.0.0.1", 0))
            second.bind(("127.0.0.1", 0))
            return first.getsockname()[1], second.getsockname()[1]

    @classmethod
    def ready(cls, port: int, process: Process) -> None:
        """Wait until the backend answers on `port`; refuse one that exits or never answers."""
        deadline = time.monotonic() + cls.STARTUP
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise FailureError(what="convex-local-backend", code=process.returncode)
            connection = HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                connection.request("GET", "/version")
                if connection.getresponse().status == 200:  # noqa: PLR2004 -- HTTP OK
                    return
            except OSError:
                pass
            finally:
                connection.close()
            time.sleep(0.2)
        raise FailureError(what="convex-local-backend", detail=f"no answer on {port}")

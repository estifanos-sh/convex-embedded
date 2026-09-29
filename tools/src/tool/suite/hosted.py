from http.client import HTTPConnection, HTTPSConnection
import json
from typing import TYPE_CHECKING, Any
from urllib.parse import urlparse

from tool.core.error import FailureError, MismatchError

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace


class Hosted:
    """The deployment the hosted browser tests run against, and whether it is on this contract."""

    TIMEOUT = 30
    # `CONVEX_EMBEDDED_HOSTED=local` admits a lane's private local backend in place of HTTPS.
    LOCAL_HOSTS = frozenset({"localhost", "127.0.0.1"})

    def __init__(self, workspace: Workspace, shell: Shell) -> None:
        self.workspace = workspace
        self.shell = shell

    @property
    def contract(self) -> str:
        return self.workspace.contract("src/contract/generated.ts", "CURRENT_WIRE_CONTRACT_ID")

    def unhosted(self) -> str | None:
        """Return why the hosted tests cannot run against the configured deployment, or `None`."""
        remote = self.workspace.deployment_url()
        if not remote:
            return "VITE_CONVEX_URL names no deployment."
        url = urlparse(remote)
        local = self.workspace.value("CONVEX_EMBEDDED_HOSTED") == "local"
        if local and url.hostname not in self.LOCAL_HOSTS:
            return f"CONVEX_EMBEDDED_HOSTED=local needs a local Convex URL, received {remote}."
        if not local and url.scheme != "https":
            return f"hosted browser tests need an HTTPS Convex URL, received {remote}."
        deployment = None if local else self.workspace.value("CONVEX_DEPLOYMENT")
        if deployment:
            name = deployment.split(":", 1)[-1]
            if not (url.hostname or "").startswith(f"{name}."):
                expected = f"the one VITE_CONVEX_URL {remote} names"
                raise MismatchError(what="CONVEX_DEPLOYMENT", expected=expected, found=deployment)
        contract = self.contract
        origin = f"{url.scheme}://{url.netloc}"
        found = self.identity(url.netloc, origin, contract, secure=not local)
        if found != contract:
            return (
                f"the deployment at {origin} is at contract {found or 'missing'}, "
                f"this revision at {contract}."
            )
        self.shell.say(f"Verified Embedded deployment {origin} at contract {contract}.")
        return None

    def identity(self, host: str, origin: str, contract: str, *, secure: bool) -> str | None:
        """Return the contract the deployment at `host` answers an identity pull with."""
        answer = self.query(
            host,
            "embedded:pull",
            {"request": {"kind": "identity", "contractIds": [contract]}},
            secure=secure,
        )
        if answer.get("status") == "success":
            return (answer.get("value") or {}).get("contractId")
        data = answer.get("errorData")
        if not isinstance(data, dict) or data.get("code") != "EMBEDDED_PROTOCOL_MISMATCH":
            detail = str(answer.get("errorMessage"))
            raise FailureError(what=f"identity query to {origin}", detail=detail)
        expected = data.get("expected") or ["unknown"]
        return expected[0] if isinstance(expected[0], str) else "unknown"

    def query(
        self,
        host: str,
        path: str,
        args: dict[str, Any],
        *,
        secure: bool = True,
    ) -> dict[str, Any]:
        body = json.dumps({"path": path, "args": args, "format": "json"})
        connection = (HTTPSConnection if secure else HTTPConnection)(host, timeout=self.TIMEOUT)
        try:
            connection.request("POST", "/api/query", body, {"Content-Type": "application/json"})
            # An error status still carries the JSON answer that names the failure.
            return json.load(connection.getresponse())
        finally:
            connection.close()

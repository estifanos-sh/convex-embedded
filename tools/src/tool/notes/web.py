from functools import cached_property
import http
import http.client
import json
from typing import TYPE_CHECKING, ClassVar
from urllib.parse import urljoin, urlsplit

from tool.core.error import FailureError

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Web:
    """Read-only HTTPS for the notes: registries and pages directly, GitHub's API through `gh`.

    `gh api` carries the signed-in account's rate limit (5000 an hour against 60), so GitHub is
    read through it whenever `gh auth status` passes, and through the public API otherwise. Any
    failure reads as `None`: a missing note never fails an update.
    """

    AGENT: ClassVar[str] = "convex-embedded-tool (release notes)"
    API: ClassVar[str] = "https://api.github.com/"
    # Bytes read from one response: a package tarball or a long changelog, never more.
    LIMIT: ClassVar[int] = 64 << 20
    HOPS: ClassVar[int] = 4
    TIMEOUT: ClassVar[float] = 20.0

    def __init__(self, shell: Shell) -> None:
        self.shell = shell

    @cached_property
    def signed(self) -> bool:
        """Whether `gh` is signed in; read once, before any worker asks."""
        return self.shell.succeeds("gh", "auth", "status")

    def fetch(self, url: str, accept: str = "*/*") -> bytes | None:
        """Return the body at `url`, following redirects, or `None` for anything but a 200."""
        for _ in range(self.HOPS):
            parts = urlsplit(url)
            if parts.scheme != "https" or not parts.hostname:
                return None
            connection = http.client.HTTPSConnection(parts.hostname, timeout=self.TIMEOUT)
            path = parts.path + (f"?{parts.query}" if parts.query else "")
            try:
                connection.request(
                    "GET",
                    path,
                    headers={"User-Agent": self.AGENT, "Accept": accept},
                )
                response = connection.getresponse()
                if response.status in {301, 302, 303, 307, 308}:
                    url = urljoin(url, response.getheader("Location") or "")
                    continue
                return response.read(self.LIMIT) if response.status == http.HTTPStatus.OK else None
            except OSError, http.client.HTTPException:
                return None
            finally:
                connection.close()
        return None

    def json(self, url: str) -> object:
        body = self.fetch(url, "application/json")
        try:
            return None if body is None else json.loads(body)
        except ValueError:
            return None

    def text(self, url: str) -> str | None:
        body = self.fetch(url)
        return None if body is None else body.decode(errors="replace")

    def github(self, path: str) -> object:
        """Return GitHub's API answer for `path` (`repos/o/r/releases?page=1`), or `None`."""
        if not self.signed:
            return self.json(self.API + path)
        try:
            return json.loads(self.shell.read("gh", "api", path))
        except FailureError, OSError, ValueError:
            return None

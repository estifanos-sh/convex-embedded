from dataclasses import dataclass
from functools import cached_property
import hashlib
import os
from pathlib import Path
import re
import shlex
import tempfile

from tool.core.error import MissingError


@dataclass(frozen=True)
class Workspace:
    root: Path

    @staticmethod
    def dotenv(path: Path) -> dict[str, str]:
        """Return the assignments of a dotenv file, or none when it is absent."""
        if not path.exists():
            return {}
        values: dict[str, str] = {}
        for raw in path.read_text().splitlines():
            line = raw.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            name, _, value = line.removeprefix("export ").partition("=")
            value = value.strip()
            if value[:1] in {'"', "'"}:
                value = shlex.split(value)[0] if value else ""
            else:
                value = value.split(" #", 1)[0].strip()
            values[name.strip()] = value
        return values

    @classmethod
    def open(cls) -> Workspace:
        # tools/src/tool/core/workspace.py: uv installs the project editable, so this is the
        # checkout.
        return cls(Path(__file__).resolve().parents[4])

    @property
    def package(self) -> Path:
        return self.root / "packages/embedded"

    @property
    def env_path(self) -> Path:
        return self.root / ".env.local"

    def value(self, name: str, file: Path | None = None) -> str | None:
        """Return an environment variable, else its assignment in `file`.

        `file` defaults to the workspace `.env.local`.
        """
        override = os.environ.get(name, "").strip()
        if override:
            return override
        return self.dotenv(file or self.env_path).get(name, "").strip() or None

    def deployment_url(self) -> str:
        names = ("VITE_CONVEX_URL", "CONVEX_URL")
        for name in names:
            if value := os.environ.get(name, "").strip():
                return value
        file = self.dotenv(self.env_path)
        return next((file[name].strip() for name in names if file.get(name, "").strip()), "")

    def environment(self) -> dict[str, str]:
        """Return what the TypeScript tests read from their environment.

        That is the workspace `.env.local`, and the fixture deployment's URL and admin key. A
        variable already set wins.
        """
        values = self.dotenv(self.env_path)
        fixture = self.dotenv(self.package / "tests/fixture/.env.local")
        if url := fixture.get("VITE_CONVEX_URL") or fixture.get("CONVEX_URL"):
            values["CONVEX_EMBEDDED_FIXTURE_URL"] = url
        if key := fixture.get("CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY"):
            values["CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY"] = key
        return {
            name: value for name, value in values.items() if not os.environ.get(name, "").strip()
        }

    @property
    def vp(self) -> str:
        return self.value("CONVEX_EMBEDDED_VP") or str(self.root / "node_modules/.bin/vp")

    def bin(self, name: str) -> str:
        """Return a package binary from `node_modules/.bin`, the package's before the root's."""
        for base in (self.package, self.root):
            candidate = base / "node_modules/.bin" / name
            if candidate.exists():
                return str(candidate)
        return name

    @cached_property
    def key(self) -> str:
        """Name this checkout among the lanes sharing the machine's temporary directory."""
        # The key hashes the root with its trailing separator, as the TypeScript scripts did, so
        # artifact builds keep landing in the target directory they already warmed.
        return hashlib.sha256(f"{self.root}{os.sep}".encode()).hexdigest()[:16]

    @cached_property
    def target_dir(self) -> Path:
        configured = self.value("CARGO_TARGET_DIR")
        if configured:
            return self.root / configured
        return Path(tempfile.gettempdir()) / "embedded-target" / self.key

    @property
    def scratch(self) -> Path:
        """This checkout's own directory for `tool` logs, reports and locks, which git ignores."""
        directory = self.root / "target/tool"
        directory.mkdir(parents=True, exist_ok=True)
        return directory

    def temporary(self, prefix: str) -> tempfile.TemporaryDirectory[str]:
        """Return a fresh directory of this checkout's, removed on exit.

        It sits outside the checkout, so nothing in it resolves a module from the workspace.
        """
        return tempfile.TemporaryDirectory(prefix=prefix, dir=self.outside)

    def private(self, prefix: str) -> Path:
        """Return a fresh directory like `temporary`'s that the caller removes."""
        return Path(tempfile.mkdtemp(prefix=prefix, dir=self.outside))

    @property
    def outside(self) -> Path:
        directory = Path(tempfile.gettempdir()) / "convex-embedded" / self.key
        directory.mkdir(parents=True, exist_ok=True)
        return directory

    def contract(self, source: str, name: str) -> str:
        """Return a generated contract id, read from the TypeScript module the generator wrote."""
        text = (self.package / source).read_text()
        match = re.search(rf'{name}\s*=\s*"([^"]+)"', text)
        if match is None:
            raise MissingError(what=f"{name} in {source}")
        return match.group(1)

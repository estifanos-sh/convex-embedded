from datetime import UTC, datetime, timedelta
import re
from typing import ClassVar

from tool.core.command import Command


class Update(Command):
    """Move every dependency to its latest release, from the one place each is versioned.

    The nightly stays a dated channel because the contract IDs digest rustdoc JSON, whose shape
    moves between nightlies; every machine on one date derives the same IDs.
    """

    name = "update"
    summary = "Move every dependency to its latest release."
    panel = "Set up"
    examples = (
        ("tool update", "pnpm, cargo, uv, then yesterday's nightly"),
        ("tool generate", "then regenerate, and validate"),
    )

    # Versions another tool owns: Expo SDK 54 fixes these minors, and `expo install --fix` moves
    # them with the SDK.
    HELD: ClassVar[tuple[str, ...]] = (
        "expo",
        "expo-*",
        "react",
        "react-dom",
        "@types/react",
        "react-native",
        "react-native-*",
        "react-test-renderer",
        "@types/react-test-renderer",
    )

    @Command.line
    def run(self) -> None:
        shell = self.shell
        shell.run("pnpm", "update", "--recursive", "--latest", *(f"!{name}" for name in self.HELD))
        shell.run("cargo", "upgrade", "--incompatible", "allow")
        shell.run("cargo", "update")
        shell.run("uv", "lock", "--upgrade")
        self.nightly()
        self.output.result("next: uv run tool generate, then uv run tool validate")

    def nightly(self) -> None:
        """Point rust-toolchain.toml at yesterday's nightly, the newest one surely published."""
        path = self.workspace.root / "rust-toolchain.toml"
        date = (datetime.now(UTC) - timedelta(days=1)).date().isoformat()
        path.write_text(
            re.sub(r'channel = "nightly-[0-9-]+"', f'channel = "nightly-{date}"', path.read_text()),
        )
        self.shell.run("rustup", "toolchain", "install")

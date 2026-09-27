from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.release.platform import Platform

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Preview:
    """A package preview: the packed archives as assets of a GitHub prerelease, never npm."""

    shell: Shell
    repository: str

    @staticmethod
    def tag(sha: str) -> str:
        return f"embedded-preview-{sha[:12]}"

    def url(self, sha: str) -> str:
        return (
            f"https://github.com/{self.repository}/releases/download/{self.tag(sha)}"
            "/convex-embedded.tgz"
        )

    def publish(self, sha: str, artifacts: Path) -> None:
        """Create the preview release on `sha` with every archive, or replace its assets."""
        tag = self.tag(sha)
        archives = sorted(artifacts.glob("*.tgz"))
        repository = ("--repo", self.repository)
        if self.shell.succeeds("gh", "release", "view", tag, *repository):
            self.shell.run("gh", "release", "upload", tag, *archives, *repository, "--clobber")
            return
        self.shell.run(
            "gh",
            "release",
            "create",
            tag,
            *archives,
            *repository,
            "--target",
            sha,
            "--prerelease",
            "--title",
            f"Embedded preview {sha[:12]}",
            "--notes",
            f"Complete {Platform.PACKAGE} preview assembled from {sha}. "
            "This is not an npm release.",
        )

    def summary(self, sha: str) -> str:
        tag = self.tag(sha)
        package = Platform.PACKAGE
        return (
            "## Download and install this private-repository preview\n\n"
            "Authenticate `gh`, then run:\n\n"
            f"`gh release download {tag} --repo {self.repository} --pattern "
            "'convex-embedded*.tgz' --dir . --clobber`\n\n"
            "Then add the root package together with the Node addon for this machine's target\n"
            "(`darwin-arm64`, `linux-arm64-gnu`, `linux-x64-gnu`, or `win32-x64`):\n\n"
            f'`pnpm add "{package}@file:./convex-embedded.tgz" '
            f'"{package}-darwin-arm64@file:./convex-embedded-darwin-arm64.tgz" convex`\n'
        )

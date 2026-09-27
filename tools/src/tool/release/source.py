from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import InvalidError, MismatchError, RefusalError
from tool.release.mode import Mode

if TYPE_CHECKING:
    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Source:
    """The commit a release builds, and the annotated tag binding it to its package's digest."""

    BINDING: ClassVar[str] = "Embedded package SHA-256: "
    PUBLISHING: ClassVar[frozenset[Mode]] = frozenset({Mode.PRERELEASE, Mode.RELEASE})
    DIGEST: ClassVar[re.Pattern[str]] = re.compile(r"[0-9a-f]{64}")
    BOT: ClassVar[tuple[str, ...]] = (
        "-c",
        "user.name=github-actions[bot]",
        "-c",
        "user.email=41898282+github-actions[bot]@users.noreply.github.com",
    )

    shell: Shell

    @property
    def head(self) -> str:
        return self.git("rev-parse", "HEAD")

    def git(self, *args: str) -> str:
        return self.shell.read("git", *args).strip()

    def pin(self, mode: Mode, *, tag: str | None, expected: str | None) -> str:
        """Return the checked-out commit, refusing one a release may not build.

        A release builds only a commit main already reaches; its checkout fetched `origin/main`,
        and this job holds no credentials to fetch again.
        """
        sha = self.checked(expected)
        if mode in self.PUBLISHING:
            if not self.shell.succeeds("git", "merge-base", "--is-ancestor", sha, "origin/main"):
                raise RefusalError(
                    action=f"release {sha}",
                    reason="an npm release builds a commit main already reaches",
                )
            if tag:
                self.pointed(tag, sha)
        return sha

    def checked(self, expected: str | None) -> str:
        sha = self.head
        if expected and sha != expected:
            raise MismatchError(what="the checked-out source", expected=expected, found=sha)
        return sha

    def tagged(self, tag: str) -> str | None:
        if not self.shell.succeeds("git", "rev-parse", "--verify", f"refs/tags/{tag}"):
            return None
        return self.git("rev-list", "-n", "1", tag)

    def pointed(self, tag: str, sha: str) -> None:
        found = self.tagged(tag)
        if found is not None and found != sha:
            raise MismatchError(what=f"tag {tag}", expected=sha, found=found)

    def tag(self, tag: str, *, expected: str, assembled: str, digest: str) -> None:
        """Create the release tag on `expected` bound to `digest` and push it, or verify it."""
        self.checked(expected)
        if assembled != expected:
            raise MismatchError(
                what="the assembled package's source",
                expected=expected,
                found=assembled,
            )
        if not self.DIGEST.fullmatch(digest):
            raise InvalidError(
                what="the assembled package's digest",
                expected="a SHA-256",
                received=digest or "nothing",
            )
        found = self.tagged(tag)
        if found is None:
            self.shell.run(
                "git",
                *self.BOT,
                "tag",
                "-a",
                tag,
                expected,
                "-m",
                self.BINDING + digest,
            )
            self.shell.run("git", "push", "origin", f"refs/tags/{tag}")
            return
        if found != expected:
            raise MismatchError(what=f"tag {tag}", expected=expected, found=found)
        if self.git("cat-file", "-t", f"refs/tags/{tag}") != "tag":
            raise InvalidError(what=f"tag {tag}", expected="annotated with its package digest")
        self.bound(tag, digest)

    def bound(self, tag: str, digest: str) -> None:
        if self.BINDING + digest not in self.git("cat-file", "-p", f"refs/tags/{tag}"):
            raise MismatchError(
                what=f"the package digest tag {tag} binds",
                expected=digest,
                found="another",
            )

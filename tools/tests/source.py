import os
import shutil
import subprocess
from typing import TYPE_CHECKING

import pytest

from tool.core.error import InvalidError, MismatchError, RefusalError
from tool.core.shell import Shell
from tool.release.mode import Mode
from tool.release.source import Source

if TYPE_CHECKING:
    from pathlib import Path

DIGEST = "a" * 64
GIT = shutil.which("git") or "git"


class Repo:
    """A git checkout with a bare `origin`, as a release job's checkout sees it."""

    def __init__(self, root: Path) -> None:
        self.origin = root / "origin.git"
        self.root = root / "checkout"
        self.root.mkdir()
        identity = {"GIT_AUTHOR_NAME": "T", "GIT_AUTHOR_EMAIL": "t@example.com"}
        committer = {"GIT_COMMITTER_NAME": "T", "GIT_COMMITTER_EMAIL": "t@example.com"}
        isolated = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        self.env = {**os.environ, **identity, **committer, **isolated}
        self.git("init", "--bare", str(self.origin), cwd=root)
        self.git("init", "-b", "main")
        self.git("remote", "add", "origin", str(self.origin))

    def git(self, *args: str, cwd: Path | None = None) -> str:
        return subprocess.run(
            [GIT, *args],
            cwd=cwd or self.root,
            env=self.env,
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()

    def commit(self, name: str) -> str:
        self.git("commit", "--allow-empty", "-q", "-m", name)
        return self.git("rev-parse", "HEAD")

    def publish(self) -> None:
        """Make `origin/main` the current commit, as a full-depth checkout fetches it."""
        self.git("push", "-q", "origin", "HEAD:main")
        self.git("fetch", "-q", "origin")

    @property
    def source(self) -> Source:
        return Source(Shell(self.root, env=self.env))


@pytest.fixture
def repo(tmp_path: Path) -> Repo:
    return Repo(tmp_path)


def test_a_preview_pins_whatever_is_checked_out(repo: Repo) -> None:
    sha = repo.commit("one")
    assert repo.source.pin(Mode.PREVIEW, tag=None, expected=None) == sha


def test_a_checkout_other_than_the_expected_source_is_refused(repo: Repo) -> None:
    repo.commit("one")
    with pytest.raises(MismatchError, match="checked-out source"):
        repo.source.pin(Mode.VERIFY, tag=None, expected="0" * 40)


def test_a_release_of_a_commit_main_does_not_reach_is_refused(repo: Repo) -> None:
    repo.commit("one")
    repo.publish()
    repo.commit("unmerged")
    with pytest.raises(RefusalError, match="main already reaches"):
        repo.source.pin(Mode.RELEASE, tag="v1.0.0", expected=None)


def test_a_release_whose_tag_names_another_commit_is_refused(repo: Repo) -> None:
    first = repo.commit("one")
    repo.git("tag", "v1.0.0", first)
    repo.commit("two")
    repo.publish()
    with pytest.raises(MismatchError, match=r"tag v1\.0\.0"):
        repo.source.pin(Mode.RELEASE, tag="v1.0.0", expected=None)
    assert repo.source.pin(Mode.RELEASE, tag="v2.0.0", expected=None) == repo.git(
        "rev-parse",
        "HEAD",
    )


def test_a_new_tag_is_annotated_with_the_digest_and_pushed(repo: Repo) -> None:
    sha = repo.commit("one")
    repo.source.tag("v1.0.0", expected=sha, assembled=sha, digest=DIGEST)
    assert repo.git("cat-file", "-t", "refs/tags/v1.0.0") == "tag"
    assert f"{Source.BINDING}{DIGEST}" in repo.git("cat-file", "-p", "refs/tags/v1.0.0")
    assert repo.git("ls-remote", "--tags", "origin").endswith("refs/tags/v1.0.0^{}")
    repo.source.tag("v1.0.0", expected=sha, assembled=sha, digest=DIGEST)
    repo.source.bound("v1.0.0", DIGEST)


def test_an_existing_tag_must_be_annotated_and_bound_to_the_same_digest(repo: Repo) -> None:
    sha = repo.commit("one")
    repo.git("tag", "light", sha)
    with pytest.raises(InvalidError, match="annotated"):
        repo.source.tag("light", expected=sha, assembled=sha, digest=DIGEST)
    repo.source.tag("v1.0.0", expected=sha, assembled=sha, digest=DIGEST)
    with pytest.raises(MismatchError, match="binds"):
        repo.source.tag("v1.0.0", expected=sha, assembled=sha, digest="b" * 64)


@pytest.mark.parametrize(
    ("assembled", "digest", "error"),
    [("0" * 40, DIGEST, MismatchError), (None, "not-a-digest", InvalidError)],
)
def test_a_tag_needs_the_assembled_source_and_a_digest(
    repo: Repo,
    assembled: str | None,
    digest: str,
    error: type[Exception],
) -> None:
    sha = repo.commit("one")
    with pytest.raises(error):
        repo.source.tag("v1.0.0", expected=sha, assembled=assembled or sha, digest=digest)
    assert repo.git("tag", "--list") == ""

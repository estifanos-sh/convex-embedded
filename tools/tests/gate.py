import pytest

from tool.core.error import InvalidError, RefusalError
from tool.release.gate import Gate


def dispatch(mode: str, tag: str = "", workflow: str = Gate.MAIN) -> Gate:
    return Gate(
        event="workflow_dispatch",
        workflow=workflow,
        mode=mode,
        ref="main",
        tag=tag,
        draft=False,
        labelled=False,
        head="",
    )


def pull(*, draft: bool, labelled: bool) -> Gate:
    return Gate(
        event="pull_request",
        workflow="refs/pull/7/merge",
        mode="",
        ref="",
        tag="",
        draft=draft,
        labelled=labelled,
        head="abc123",
    )


def test_a_ready_labelled_pull_request_builds_a_preview_of_its_head() -> None:
    resolved = pull(draft=False, labelled=True).resolve()
    assert resolved == {"enabled": "true", "mode": "preview", "ref": "abc123"}


@pytest.mark.parametrize(("draft", "labelled"), [(True, True), (False, False)])
def test_a_draft_or_unlabelled_pull_request_builds_nothing(*, draft: bool, labelled: bool) -> None:
    assert pull(draft=draft, labelled=labelled).resolve() == {"enabled": "false"}


def test_a_push_builds_nothing() -> None:
    gate = Gate(
        event="push",
        workflow=Gate.MAIN,
        mode="",
        ref="",
        tag="",
        draft=False,
        labelled=False,
        head="",
    )
    assert gate.resolve() == {"enabled": "false"}


@pytest.mark.parametrize("mode", ["verify", "preview"])
def test_a_dispatch_without_npm_builds_its_ref_and_needs_no_tag(mode: str) -> None:
    assert dispatch(mode).resolve() == {"enabled": "true", "mode": mode, "ref": "main"}


@pytest.mark.parametrize(
    ("mode", "tag", "version"),
    [("release", "v1.2.3", "1.2.3"), ("prerelease", "v1.2.3-rc.1", "1.2.3-rc.1")],
)
def test_an_npm_dispatch_names_its_version_from_its_tag(mode: str, tag: str, version: str) -> None:
    resolved = dispatch(mode, tag).resolve()
    assert resolved == {
        "enabled": "true",
        "mode": mode,
        "ref": "main",
        "version": version,
        "tag": tag,
    }


@pytest.mark.parametrize(
    ("mode", "tag"),
    [
        ("release", ""),
        ("release", "1.2.3"),
        ("release", "v"),
        ("release", "v1.2.3-rc.1"),
        ("prerelease", "v1.2.3"),
    ],
)
def test_an_npm_dispatch_refuses_a_tag_its_mode_cannot_publish(mode: str, tag: str) -> None:
    with pytest.raises(InvalidError):
        dispatch(mode, tag).resolve()


def test_a_dispatch_of_a_workflow_from_another_branch_is_refused() -> None:
    with pytest.raises(RefusalError, match="from main"):
        dispatch("verify", workflow="refs/heads/feature").resolve()

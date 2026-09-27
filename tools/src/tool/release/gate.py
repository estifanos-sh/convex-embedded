from dataclasses import dataclass
from typing import ClassVar

from tool.core.error import InvalidError, RefusalError
from tool.release.mode import Mode


@dataclass(frozen=True, slots=True)
class Gate:
    """Whether a `publish.yml` run builds a package, in which mode, and from which ref.

    A dispatch from main builds what it names; a ready pull request labelled `package preview`
    builds a preview of its head; nothing else builds.
    """

    MAIN: ClassVar[str] = "refs/heads/main"

    event: str
    workflow: str
    mode: str
    ref: str
    tag: str
    draft: bool
    labelled: bool
    head: str

    def resolve(self) -> dict[str, str]:
        if self.event == "workflow_dispatch":
            return self.dispatch()
        if self.event == "pull_request" and not self.draft and self.labelled:
            return {"enabled": "true", "mode": Mode.PREVIEW, "ref": self.head}
        return {"enabled": "false"}

    def dispatch(self) -> dict[str, str]:
        if self.workflow != self.MAIN:
            raise RefusalError(
                action=f"build a package from {self.workflow}",
                reason="a release dispatches the reviewed workflow from main",
            )
        mode = Mode(self.mode)
        resolved = {"enabled": "true", "mode": str(mode), "ref": self.ref}
        if mode not in {Mode.PRERELEASE, Mode.RELEASE}:
            return resolved
        version = self.tag.removeprefix("v")
        if version in {"", self.tag}:
            raise InvalidError(
                what=f"the {mode} tag",
                expected="v<version>",
                received=self.tag or "nothing",
            )
        if (mode is Mode.PRERELEASE) != ("-" in version):
            expected = (
                "an x.y.z-prerelease tag" if mode is Mode.PRERELEASE else "a stable x.y.z tag"
            )
            raise InvalidError(what=f"the {mode} tag", expected=expected, received=self.tag)
        return {**resolved, "version": version, "tag": self.tag}

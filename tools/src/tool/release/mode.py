from enum import StrEnum


class Mode(StrEnum):
    """What a release step verifies the version for."""

    VERIFY = "verify"
    PREVIEW = "preview"
    PRERELEASE = "prerelease"
    RELEASE = "release"

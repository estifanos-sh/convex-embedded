from dataclasses import dataclass


@dataclass(frozen=True, slots=True)
class Step:
    """A `tool release` step: its name, what it does, and the arguments it takes."""

    name: str
    summary: str
    parameters: tuple[str, ...] = ()


STEPS = (
    Step("build-version", "Stamp the version tsdown emits.", ("--version",)),
    Step(
        "prepare",
        "Resolve catalogs, pin platform addons, strip lifecycle scripts.",
        ("--version",),
    ),
    Step("platforms", "Assemble one npm package per Node target from dist/native."),
    Step("verify-platforms", "Verify the platform packages.", ("mode",)),
    Step("pack-platforms", "Verify and npm-pack the platform packages.", ("destination", "mode")),
    Step("verify", "Verify the assembled package directory.", ("mode",)),
    Step(
        "pack",
        "Verify and npm-pack the package, then verify the tarball.",
        ("destination", "mode"),
    ),
    Step("verify-tarball", "Verify a packed tarball.", ("tarball", "mode")),
    Step(
        "qualify",
        "Install a packed tarball into a fresh consumer and import it.",
        ("tarball", "mode"),
    ),
    Step("published-readme", "Verify npm renders the package's README.", ("specifier",)),
)

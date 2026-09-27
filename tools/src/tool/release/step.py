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
    Step(
        "published-readme",
        "Verify npm renders the package's README, waiting for the registry to store it.",
        ("specifier",),
    ),
    Step(
        "gate",
        "publish.yml: resolve whether this run builds a package, its mode, ref, version and tag.",
    ),
    Step(
        "source",
        "Pin the checked-out commit; a release must build one main reaches, under its tag.",
        ("mode", "--tag", "--expect"),
    ),
    Step("digest", "Write a packed tarball's SHA-256 as a step output.", ("tarball",)),
    Step(
        "tag",
        "Create and push the release tag bound to the package digest, or verify the existing one.",
        ("--tag", "--expect", "--assembled", "--digest"),
    ),
    Step(
        "preview",
        "Publish the packed archives as a GitHub prerelease and describe how to install them.",
        ("directory", "--sha"),
    ),
    Step(
        "resolve",
        "Check a downloaded root tarball against its release tag and whether npm holds it.",
        ("tarball", "mode", "--tag", "--version", "--digest"),
    ),
    Step(
        "stage-platforms",
        "Unpack each platform package npm does not hold yet, for `npm publish`.",
        ("directory", "destination", "--version"),
    ),
    Step(
        "stage",
        "Unpack the qualified root tarball for `npm publish`, proving a repack is byte-identical.",
        ("tarball", "destination", "--digest"),
    ),
)

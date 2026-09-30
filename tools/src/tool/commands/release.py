from pathlib import Path
from typing import Annotated, ClassVar

import typer

from tool.core.command import Command
from tool.release.actions import Actions
from tool.release.catalog import Catalog
from tool.release.gate import Gate
from tool.release.mode import Mode
from tool.release.package import Package
from tool.release.preview import Preview
from tool.release.publication import Publication
from tool.release.registry import Registry
from tool.release.source import Source
from tool.release.tarball import Tarball


class Release(Command):
    """`tool release`: assemble, verify, pack and qualify the npm packages.

    Publishing itself stays in `publish.yml`, which runs these steps.
    """

    name = "release"
    summary = "Assemble, verify, pack and qualify the npm packages."
    panel = "Ship"
    verbs = (
        "build_version",
        "prepare",
        "platforms",
        "verify_platforms",
        "pack_platforms",
        "verify",
        "pack",
        "verify_tarball",
        "qualify",
        "published_readme",
        "gate",
        "source",
        "digest",
        "tag",
        "preview",
        "resolve",
        "stage_platforms",
        "stage",
    )
    examples = (
        ("tool release prepare --version 1.2.0", "pin catalogs and addons"),
        ("tool release pack artifacts release", "npm-pack into artifacts/"),
        ("tool release qualify artifacts/x.tgz verify", "install it and import it"),
    )
    MODE: ClassVar[str] = "What the version is verified for: verify, preview, prerelease, release."
    DIR: ClassVar[str] = "The package directory."
    TAG: ClassVar[str] = "The release tag, `vVERSION`."
    SHA: ClassVar[str] = "The commit the run must build."
    DIGEST: ClassVar[str] = "The packed root tarball's SHA-256."

    def package(self, directory: Path | None) -> Package:
        return Package((directory or self.workspace.package).resolve())

    @Command.line
    def build_version(
        self,
        *,
        version: Annotated[str | None, typer.Option(help="The version to stamp.")] = None,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Stamp the version tsdown emits."""
        self.package(dir).stamp((version or "").strip() or None)

    @Command.line
    def prepare(
        self,
        *,
        version: Annotated[str | None, typer.Option(help="The version to prepare.")] = None,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Resolve catalogs, pin platform addons, strip lifecycle scripts."""
        catalog = Catalog.open(self.workspace.root)
        self.package(dir).prepare(catalog, (version or "").strip() or None)

    @Command.line
    def platforms(
        self,
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Assemble one npm package per Node target from dist/native."""
        self.package(dir).platforms()

    @Command.line
    def verify_platforms(
        self,
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Verify the platform packages."""
        self.package(dir).verify_platforms(mode)

    @Command.line
    def pack_platforms(
        self,
        destination: Annotated[
            Path,
            typer.Argument(metavar="DESTINATION", help="Where tarballs go."),
        ],
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Verify and npm-pack the platform packages."""
        self.package(dir).pack_platforms(self.shell, destination.resolve(), mode)

    @Command.line
    def verify(
        self,
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Verify the assembled package directory."""
        self.package(dir).verify(mode)

    @Command.line
    def pack(
        self,
        destination: Annotated[
            Path,
            typer.Argument(metavar="DESTINATION", help="Where tarballs go."),
        ],
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Verify and npm-pack the package, then verify the tarball."""
        self.package(dir).pack(self.shell, destination.resolve(), mode)

    @Command.line
    def verify_tarball(
        self,
        tarball: Annotated[
            Path,
            typer.Argument(
                metavar="TARBALL",
                exists=True,
                dir_okay=False,
                help="A packed tarball.",
            ),
        ],
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
    ) -> None:
        """Verify a packed tarball."""
        Tarball(tarball.resolve()).verify(mode)

    @Command.line
    def qualify(
        self,
        tarball: Annotated[
            Path,
            typer.Argument(
                metavar="TARBALL",
                exists=True,
                dir_okay=False,
                help="A packed tarball.",
            ),
        ],
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
    ) -> None:
        """Install a packed tarball into a fresh consumer and import it."""
        Tarball(tarball.resolve()).qualify(self.workspace, self.shell, mode)

    @Command.line
    def published_readme(
        self,
        specifier: Annotated[str, typer.Argument(metavar="SPECIFIER", help="name@version on npm.")],
        *,
        dir: Annotated[  # noqa: A002 -- the option's name
            Path | None,
            typer.Option(exists=True, file_okay=False, help=DIR, show_default="the package"),
        ] = None,
    ) -> None:
        """Verify npm renders the README, waiting for the registry to store it."""
        self.package(dir).published(self.shell, specifier)

    @property
    def actions(self) -> Actions:
        """Where a publish.yml step's outputs and summary go: `$GITHUB_OUTPUT` and its summary."""
        env = self.shell.env
        outputs, summary = env.get("GITHUB_OUTPUT"), env.get("GITHUB_STEP_SUMMARY")
        return Actions(
            Path(outputs) if outputs else None,
            Path(summary) if summary else None,
            self.output,
        )

    @Command.line
    def gate(self) -> None:
        """Decide whether publish.yml builds a package: mode, ref, version, tag."""
        env = self.shell.env
        self.actions.write(
            Gate(
                event=env.get("EVENT", ""),
                workflow=env.get("WORKFLOW_REF", ""),
                mode=env.get("INPUT_MODE", ""),
                ref=env.get("INPUT_REF", ""),
                tag=env.get("INPUT_TAG", ""),
                draft=env.get("IS_DRAFT") == "true",
                labelled=env.get("PACKAGE_PREVIEW") == "true",
                head=env.get("PR_SHA", ""),
            ).resolve(),
        )

    @Command.line
    def source(
        self,
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        tag: Annotated[str | None, typer.Option(help=TAG, show_default=False)] = None,
        expect: Annotated[str | None, typer.Option(help=SHA, show_default=False)] = None,
    ) -> None:
        """Pin the checked-out commit; a release builds one main reaches, tagged."""
        sha = Source(self.shell).pin(mode, tag=tag, expected=expect)
        self.actions.write({"sha": sha})

    @Command.line
    def digest(
        self,
        tarball: Annotated[
            Path,
            typer.Argument(
                metavar="TARBALL",
                exists=True,
                dir_okay=False,
                help="A packed tarball.",
            ),
        ],
    ) -> None:
        """Write a packed tarball's SHA-256 as a step output."""
        self.actions.write({"sha256": Tarball(tarball.resolve()).digest})

    @Command.line
    def tag(
        self,
        *,
        tag: Annotated[str, typer.Option(help=TAG)],
        expect: Annotated[str, typer.Option(help=SHA)],
        assembled: Annotated[str, typer.Option(help="The commit the package was assembled from.")],
        digest: Annotated[str, typer.Option(help=DIGEST)],
    ) -> None:
        """Push the release tag bound to the package digest, or verify it."""
        Source(self.shell).tag(tag, expected=expect, assembled=assembled, digest=digest)
        self.actions.write({"sha": expect, "tag": tag, "tarball_sha256": digest})

    @Command.line
    def preview(
        self,
        directory: Annotated[
            Path,
            typer.Argument(
                metavar="DIRECTORY",
                exists=True,
                file_okay=False,
                help="The packed archives.",
            ),
        ],
        *,
        sha: Annotated[str, typer.Option(help=SHA)],
    ) -> None:
        """Publish the archives as a GitHub prerelease; say how to install them."""
        preview = Preview(self.shell, self.shell.env.get("GITHUB_REPOSITORY", ""))
        preview.publish(sha, directory.resolve())
        self.actions.describe(preview.summary(sha))
        self.actions.write({"tag": preview.tag(sha), "url": preview.url(sha)})

    @property
    def publication(self) -> tuple[Registry, Publication]:
        registry = Registry(self.shell)
        return registry, Publication(registry.holds, Source(self.shell))

    @Command.line
    def resolve(
        self,
        tarball: Annotated[
            Path,
            typer.Argument(
                metavar="TARBALL",
                exists=True,
                dir_okay=False,
                help="The root tarball.",
            ),
        ],
        mode: Annotated[Mode, typer.Argument(metavar="MODE", help=MODE)],
        *,
        tag: Annotated[str, typer.Option(help=TAG)],
        version: Annotated[str, typer.Option(help="The version the tarball must hold.")],
        digest: Annotated[str, typer.Option(help=DIGEST)],
    ) -> None:
        """Check a root tarball against its tag, and whether npm holds it."""
        _, publication = self.publication
        self.actions.write(
            publication.resolve(
                Tarball(tarball.resolve()),
                mode,
                tag=tag,
                version=version,
                digest=digest,
            ),
        )

    @Command.line
    def stage_platforms(
        self,
        directory: Annotated[
            Path,
            typer.Argument(
                metavar="DIRECTORY",
                exists=True,
                file_okay=False,
                help="The packed archives.",
            ),
        ],
        destination: Annotated[
            Path,
            typer.Argument(metavar="DESTINATION", help="Where they unpack."),
        ],
        *,
        version: Annotated[str, typer.Option(help="The version being published.")],
    ) -> None:
        """Unpack each platform package npm does not hold yet, for `npm publish`."""
        _, publication = self.publication
        staged = publication.platforms(directory.resolve(), destination.resolve(), version)
        self.actions.write({"directories": " ".join(str(path) for path in staged)})

    @Command.line
    def stage(
        self,
        tarball: Annotated[
            Path,
            typer.Argument(
                metavar="TARBALL",
                exists=True,
                dir_okay=False,
                help="The qualified tarball.",
            ),
        ],
        destination: Annotated[
            Path,
            typer.Argument(metavar="DESTINATION", help="Where it unpacks."),
        ],
        *,
        digest: Annotated[str, typer.Option(help=DIGEST)],
    ) -> None:
        """Unpack the qualified tarball for `npm publish`; a repack is identical."""
        registry, _ = self.publication
        directory = Publication.stage(
            Tarball(tarball.resolve()),
            destination.resolve(),
            digest,
            registry.repack,
        )
        self.actions.write({"directory": str(directory)})

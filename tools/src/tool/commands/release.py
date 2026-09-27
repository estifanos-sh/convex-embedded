from pathlib import Path
from typing import TYPE_CHECKING, override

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
from tool.release.step import STEPS
from tool.release.tarball import Tarball

if TYPE_CHECKING:
    from argparse import ArgumentParser, Namespace


class Release(Command):
    """`tool release`: assemble, verify, pack and qualify the npm packages.

    Publishing itself stays in `publish.yml`, which runs these steps.
    """

    name = "release"
    summary = "Assemble, verify, pack and qualify the npm packages (publishing stays in CI)."

    @override
    @classmethod
    def arguments(cls, parser: ArgumentParser) -> None:
        parser.add_argument("--dir", type=Path, help="the package directory (default: the package)")
        steps = parser.add_subparsers(dest="step", required=True, metavar="<step>")
        for step in STEPS:
            sub = steps.add_parser(step.name, help=step.summary, description=step.summary)
            for parameter in step.parameters:
                match parameter:
                    case "mode":
                        sub.add_argument("mode", type=Mode, choices=list(Mode))
                    case "destination" | "tarball" | "directory":
                        sub.add_argument(parameter, type=Path)
                    case _:
                        sub.add_argument(parameter)

    @override
    def run(self, args: Namespace) -> None:
        match args.step:
            case "verify-tarball":
                Tarball(args.tarball.resolve()).verify(args.mode)
            case "qualify":
                Tarball(args.tarball.resolve()).qualify(self.workspace, self.shell, args.mode)
            case "gate" | "source" | "digest" | "tag" | "preview":
                self.actions().write(self.workflow(args))
            case "resolve" | "stage-platforms" | "stage":
                self.actions().write(self.publication(args))
            case _:
                self.package(args)

    def actions(self) -> Actions:
        env = self.shell.env
        outputs, summary = env.get("GITHUB_OUTPUT"), env.get("GITHUB_STEP_SUMMARY")
        return Actions(
            Path(outputs) if outputs else None,
            Path(summary) if summary else None,
            self.output,
        )

    def workflow(self, args: Namespace) -> dict[str, str]:
        env = self.shell.env
        source = Source(self.shell)
        match args.step:
            case "gate":
                return Gate(
                    event=env.get("EVENT", ""),
                    workflow=env.get("WORKFLOW_REF", ""),
                    mode=env.get("INPUT_MODE", ""),
                    ref=env.get("INPUT_REF", ""),
                    tag=env.get("INPUT_TAG", ""),
                    draft=env.get("IS_DRAFT") == "true",
                    labelled=env.get("PACKAGE_PREVIEW") == "true",
                    head=env.get("PR_SHA", ""),
                ).resolve()
            case "source":
                return {"sha": source.pin(args.mode, tag=args.tag, expected=args.expect)}
            case "digest":
                return {"sha256": Tarball(args.tarball.resolve()).digest}
            case "tag":
                source.tag(
                    args.tag,
                    expected=args.expect,
                    assembled=args.assembled,
                    digest=args.digest,
                )
                return {"sha": args.expect, "tag": args.tag, "tarball_sha256": args.digest}
            case _:
                preview = Preview(self.shell, env.get("GITHUB_REPOSITORY", ""))
                preview.publish(args.sha, args.directory.resolve())
                self.actions().describe(preview.summary(args.sha))
                return {"tag": preview.tag(args.sha), "url": preview.url(args.sha)}

    def publication(self, args: Namespace) -> dict[str, str]:
        registry = Registry(self.shell)
        publication = Publication(registry.holds, Source(self.shell))
        match args.step:
            case "resolve":
                return publication.resolve(
                    Tarball(args.tarball.resolve()),
                    args.mode,
                    tag=args.tag,
                    version=args.version,
                    digest=args.digest,
                )
            case "stage-platforms":
                staged = publication.platforms(
                    args.directory.resolve(),
                    args.destination.resolve(),
                    args.version,
                )
                return {"directories": " ".join(str(path) for path in staged)}
            case _:
                directory = Publication.stage(
                    Tarball(args.tarball.resolve()),
                    args.destination.resolve(),
                    args.digest,
                    registry.repack,
                )
                return {"directory": str(directory)}

    def package(self, args: Namespace) -> None:
        package = Package((args.dir or self.workspace.package).resolve())
        version = (getattr(args, "version", None) or "").strip() or None
        match args.step:
            case "build-version":
                package.stamp(version)
            case "prepare":
                package.prepare(Catalog.open(self.workspace.root), version)
            case "platforms":
                package.platforms()
            case "verify-platforms":
                package.verify_platforms(args.mode)
            case "pack-platforms":
                package.pack_platforms(self.shell, args.destination.resolve(), args.mode)
            case "verify":
                package.verify(args.mode)
            case "pack":
                package.pack(self.shell, args.destination.resolve(), args.mode)
            case "published-readme":
                package.published(self.shell, args.specifier)

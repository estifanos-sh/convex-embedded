from pathlib import Path
from typing import TYPE_CHECKING, override

from tool.core.command import Command
from tool.release.catalog import Catalog
from tool.release.mode import Mode
from tool.release.package import Package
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
                    case "destination" | "tarball":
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
            case _:
                self.package(args)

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

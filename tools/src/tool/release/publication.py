from dataclasses import dataclass
import shutil
from typing import TYPE_CHECKING

from tool.core.error import MismatchError, RefusalError
from tool.release.platform import PLATFORMS, Platform
from tool.release.tarball import Tarball

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

    from tool.release.mode import Mode
    from tool.release.source import Source


@dataclass(frozen=True, slots=True)
class Publication:
    """The packed archives `publish.yml` hands `npm publish`, verified and staged as directories.

    `published` answers whether npm already holds a specifier; publishing stays in the workflow.
    """

    # The Embedded scope is the pre-official test channel, so its newest qualified package, a
    # prerelease too, is the default install.
    CHANNEL = "latest"

    published: Callable[[str], bool]
    source: Source

    def resolve(
        self,
        tarball: Tarball,
        mode: Mode,
        *,
        tag: str,
        version: str,
        digest: str,
    ) -> dict[str, str]:
        """Check the downloaded root archive against its release tag; return what publish needs."""
        manifest = tarball.manifest
        name, packed = str(manifest.get("name")), str(manifest.get("version"))
        if name != Platform.PACKAGE:
            raise RefusalError(action=f"publish {name}", reason=f"expected {Platform.PACKAGE}")
        if tag != f"v{packed}":
            raise MismatchError(what=f"the version tag {tag} names", expected=packed, found=tag)
        if packed != version:
            raise MismatchError(what="the assembled version", expected=version, found=packed)
        if tarball.digest != digest:
            raise MismatchError(
                what="the downloaded package digest",
                expected=digest,
                found=tarball.digest,
            )
        self.source.bound(tag, digest)
        tarball.verify(mode)
        return {
            "package": name,
            "version": packed,
            "tag": tag,
            "dist_tag": self.CHANNEL,
            "published": str(self.published(f"{name}@{packed}")).lower(),
        }

    def platforms(self, artifacts: Path, destination: Path, version: str) -> list[Path]:
        """Stage each platform package npm does not hold yet as `destination/<target>`.

        Every addon must resolve on the registry before the root package naming it is published.
        """
        shutil.rmtree(destination, ignore_errors=True)
        staged: list[Path] = []
        for platform in PLATFORMS:
            tarball = Tarball(artifacts / f"convex-embedded-{platform.target}.tgz")
            manifest = tarball.manifest
            if manifest.get("name") != platform.name:
                raise RefusalError(
                    action=f"publish {manifest.get('name')}",
                    reason=f"expected {platform.name}",
                )
            if manifest.get("version") != version:
                raise MismatchError(
                    what=f"{platform.name}'s version",
                    expected=version,
                    found=manifest.get("version"),
                )
            if self.published(f"{platform.name}@{version}"):
                continue
            unpacked = tarball.unpack(destination / "unpacked")
            staged.append(unpacked.rename(destination / platform.target))
        shutil.rmtree(destination / "unpacked", ignore_errors=True)
        return staged

    @staticmethod
    def stage(
        tarball: Tarball,
        destination: Path,
        digest: str,
        repack: Callable[[Path, Path], Path],
    ) -> Path:
        """Unpack the qualified archive for a directory publish, which stores its README.

        Repacking the directory must give the qualified archive's exact bytes, so what npm
        publishes is what was qualified.
        """
        shutil.rmtree(destination, ignore_errors=True)
        directory = tarball.unpack(destination)
        repacked = Tarball(repack(directory, destination / "repacked"))
        if repacked.digest != digest:
            raise MismatchError(
                what="npm's directory publish payload",
                expected=digest,
                found=repacked.digest,
            )
        return directory

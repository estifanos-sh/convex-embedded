import io
import json
from pathlib import Path
import re
import shutil
import tarfile

import pytest

from tool.core.error import MismatchError, MissingError, RefusalError
from tool.core.shell import Shell
from tool.release.manifest import Manifest
from tool.release.mode import Mode
from tool.release.package import Package
from tool.release.platform import PLATFORMS, Platform
from tool.release.publication import Publication
from tool.release.source import Source
from tool.release.tarball import Tarball


def archive(path: Path, manifest: dict[str, str]) -> Tarball:
    path.parent.mkdir(parents=True, exist_ok=True)
    body = json.dumps(manifest).encode()
    with tarfile.open(path, "w:gz") as out:
        info = tarfile.TarInfo("package/package.json")
        info.size = len(body)
        out.addfile(info, io.BytesIO(body))
    return Tarball(path)


def platforms(artifacts: Path, version: str) -> None:
    for platform in PLATFORMS:
        manifest = {"name": platform.name, "version": version}
        archive(artifacts / f"convex-embedded-{platform.target}.tgz", manifest)


def publication(*held: str) -> Publication:
    return Publication(lambda specifier: specifier in held, Source(Shell(Path.cwd())))


def test_only_the_platform_packages_npm_lacks_are_staged(tmp_path: Path) -> None:
    platforms(tmp_path / "artifacts", "1.0.0")
    held = f"{PLATFORMS[0].name}@1.0.0"
    staged = publication(held).platforms(tmp_path / "artifacts", tmp_path / "native", "1.0.0")
    assert staged == [tmp_path / "native" / platform.target for platform in PLATFORMS[1:]]
    for directory, platform in zip(staged, PLATFORMS[1:], strict=True):
        assert json.loads((directory / "package.json").read_text())["name"] == platform.name
    assert sorted(path.name for path in (tmp_path / "native").iterdir()) == sorted(
        platform.target for platform in PLATFORMS[1:]
    )


def test_a_platform_package_of_another_version_is_refused(tmp_path: Path) -> None:
    platforms(tmp_path / "artifacts", "1.0.0")
    with pytest.raises(MismatchError, match="version"):
        publication().platforms(tmp_path / "artifacts", tmp_path / "native", "1.0.1")


def test_a_platform_archive_holding_another_package_is_refused(tmp_path: Path) -> None:
    platforms(tmp_path / "artifacts", "1.0.0")
    target = PLATFORMS[2].target
    archive(
        tmp_path / f"artifacts/convex-embedded-{target}.tgz",
        {"name": "left-pad", "version": "1.0.0"},
    )
    with pytest.raises(RefusalError, match="left-pad"):
        publication().platforms(tmp_path / "artifacts", tmp_path / "native", "1.0.0")


@pytest.mark.parametrize(
    ("name", "tag", "version", "match"),
    [
        ("left-pad", "v1.0.0", "1.0.0", "left-pad"),
        (Platform.PACKAGE, "v1.0.1", "1.0.0", "tag"),
        (Platform.PACKAGE, "v1.0.0", "1.0.1", "assembled version"),
    ],
)
def test_a_root_tarball_that_does_not_match_its_release_is_refused(
    tmp_path: Path,
    name: str,
    tag: str,
    version: str,
    match: str,
) -> None:
    tarball = archive(tmp_path / "root.tgz", {"name": name, "version": "1.0.0"})
    with pytest.raises((RefusalError, MismatchError), match=match):
        publication().resolve(
            tarball,
            Mode.RELEASE,
            tag=tag,
            version=version,
            digest=tarball.digest,
        )


def test_a_root_tarball_with_another_digest_is_refused(tmp_path: Path) -> None:
    tarball = archive(tmp_path / "root.tgz", {"name": Platform.PACKAGE, "version": "1.0.0"})
    with pytest.raises(MismatchError, match="digest"):
        publication().resolve(tarball, Mode.RELEASE, tag="v1.0.0", version="1.0.0", digest="0")


def test_the_root_stages_only_when_its_repack_is_byte_identical(tmp_path: Path) -> None:
    tarball = archive(tmp_path / "root.tgz", {"name": Platform.PACKAGE, "version": "1.0.0"})

    def same(_: Path, destination: Path) -> Path:
        destination.mkdir(parents=True)
        return Path(shutil.copyfile(tarball.path, destination / "repacked.tgz"))

    def other(_: Path, destination: Path) -> Path:
        return archive(destination / "repacked.tgz", {"name": Platform.PACKAGE}).path

    staged = Publication.stage(tarball, tmp_path / "publish", tarball.digest, same)
    assert staged == tmp_path / "publish/package"
    assert (staged / "package.json").exists()
    with pytest.raises(MismatchError, match="directory publish payload"):
        Publication.stage(tarball, tmp_path / "again", tarball.digest, other)


def test_the_package_readme_has_every_section_a_release_requires() -> None:
    """The README the tarball ships is the one in the tree, so the release check reads it."""
    root = Path(__file__).resolve().parents[2]
    Manifest.readme((root / "packages/embedded/README.md").read_text())


def test_verifying_platform_packages_never_assembled_names_the_missing_one(tmp_path: Path) -> None:
    version = "1.2.3"
    optional = {platform.name: version for platform in PLATFORMS}
    (tmp_path / "package.json").write_text(
        json.dumps(
            {"name": Platform.PACKAGE, "version": version, "optionalDependencies": optional},
        ),
    )
    with pytest.raises(MissingError, match=PLATFORMS[0].name):
        Package(tmp_path).verify_platforms(Mode.VERIFY)


def test_the_bun_loader_names_exactly_the_platform_packages_a_release_publishes() -> None:
    """A branch naming a package no release publishes fails as a missing module, not typed."""
    root = Path(__file__).resolve().parents[2]
    loader = (root / "packages/embedded/src/bun/addon.ts").read_text()
    named = set(re.findall(rf"{re.escape(Platform.PACKAGE)}-([a-z0-9-]+)/", loader))
    assert named == {platform.target for platform in PLATFORMS}

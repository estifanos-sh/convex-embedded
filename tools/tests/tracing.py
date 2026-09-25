from pathlib import Path
import shutil
import subprocess

import pytest

ROOT = Path(__file__).resolve().parents[2]
# No shipped artifact installs a tracing subscriber, so every event Turso and the Convex client emit
# is dead at runtime; compiling them out drops their callsite code and metadata (file paths,
# names, field lists) from every artifact. Tests keep them: the level cap applies to release only.
ARTIFACTS = (
    ("node", "wasm32-wasip1-threads"),
    ("node", "aarch64-apple-darwin"),
    ("mobile", "aarch64-apple-ios"),
    ("mobile", "aarch64-linux-android"),
)


@pytest.mark.parametrize(("package", "target"), ARTIFACTS)
def test_every_shipped_artifact_compiles_tracing_events_out(package: str, target: str) -> None:
    cargo = shutil.which("cargo")
    assert cargo is not None
    tree = subprocess.run(
        [
            cargo,
            "tree",
            "-p",
            package,
            "--target",
            target,
            "-e",
            "normal,features",
            "-i",
            "tracing",
            "--prefix",
            "none",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    features = {
        line.split('"')[1] for line in tree.splitlines() if line.startswith('tracing feature "')
    }
    assert "release_max_level_off" in features

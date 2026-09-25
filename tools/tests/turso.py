from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
# The browser store runs a closed statement surface, so the artifact carries only the Turso
# features that surface needs: the raw connection API, the file layer its temporary tables open
# through, and the uuid dependency the engine's incremental compiler links. Anything else is code no
# statement the store issues can reach.
BROWSER = frozenset({"conn_raw_api", "fs", "uuid"})


def test_the_browser_artifact_builds_turso_with_only_the_features_it_runs() -> None:
    cargo = shutil.which("cargo")
    assert cargo is not None
    tree = subprocess.run(
        [
            cargo,
            "tree",
            "-p",
            "node",
            "--target",
            "wasm32-wasip1-threads",
            "-e",
            "normal,features",
            "-i",
            "turso_core",
            "--prefix",
            "none",
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    features = {
        line.split('"')[1] for line in tree.splitlines() if line.startswith('turso_core feature "')
    }
    assert features == BROWSER

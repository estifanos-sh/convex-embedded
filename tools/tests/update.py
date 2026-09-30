import json
import os
import stat
from typing import TYPE_CHECKING

import pytest

from tool.commands.update import Update
from tool.core.error import RefusalError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace
from tool.pnpm.settings import Settings
from tool.pnpm.spec import Spec

if TYPE_CHECKING:
    from pathlib import Path

WORKSPACE = """packages:
  - packages/*

catalog:
  # A comment the update keeps.
  ws: ^8.21.0
  core: npm:@scope/core@^0.3.0
  vite: npm:@voidzero-dev/vite-plus-core@^0.3.0
  react: ~19.1.0
  convex-test: ^0.0.59
  local: "catalog:"
overrides:
  vite: "catalog:"
patchedDependencies:
  convex-test@0.0.59: patches/convex-test@0.0.59.patch
"""

PATCH = """diff --git a/index.js b/index.js
--- a/index.js
+++ b/index.js
@@ -1 +1 @@
-const scan = true;
+const scan = false;
"""

# `pnpm` as far as `tool update` drives it: `outdated` reports, `install` and `update` resolve
# the lockfile the test staged, `patch` extracts the staged package, and `patch-commit` writes the
# patch keyed by the bare name, as pnpm may.
PNPM = """#!/bin/sh
echo "$*" >> "$ROOT/calls"
case "$1" in
  outdated) cat "$ROOT/outdated.json"; exit 1 ;;
  install|update) cp "$ROOT/next.lock" "$ROOT/pnpm-lock.yaml" ;;
  patch) mkdir -p "$4" && cp -R "$ROOT/package/." "$4" ;;
  patch-commit)
    cp "$ROOT/patches/convex-test@0.0.59.patch" "$ROOT/patches/convex-test.patch"
    printf 'patchedDependencies:\\n  convex-test: patches/convex-test.patch\\n' \\
      >> "$ROOT/pnpm-workspace.yaml" ;;
esac
"""


class Checkout:
    """A workspace whose `pnpm` records each call and answers from staged files."""

    def __init__(self, root: Path) -> None:
        self.root = root
        (root / "bin").mkdir()
        pnpm = root / "bin/pnpm"
        pnpm.write_text(PNPM)
        pnpm.chmod(pnpm.stat().st_mode | stat.S_IXUSR)
        (root / "pnpm-workspace.yaml").write_text(WORKSPACE)
        (root / "patches").mkdir()
        (root / "patches/convex-test@0.0.59.patch").write_text(PATCH)
        (root / "package").mkdir()
        (root / "package/index.js").write_text("const scan = true;\n")
        (root / "packages/app").mkdir(parents=True)
        (root / "packages/app/package.json").write_text(
            json.dumps(
                {
                    "dependencies": {"lucide-react": "^0.577.0", "ws": "catalog:"},
                    "devDependencies": {"react-native-web": "~0.21.0"},
                },
                indent=2,
            )
            + "\n",
        )
        dependent = [{"name": "app", "location": str(root / "packages/app")}]
        latest = {
            "ws": "8.22.0",
            "@scope/core": "1.0.0",
            "@voidzero-dev/vite-plus-core": "1.0.0",
            "react": "19.3.0",
            "convex-test": "0.0.60",
            "lucide-react": "1.48.0",
            "react-native-web": "0.21.3",
        }
        (root / "outdated.json").write_text(
            json.dumps(
                {
                    name: {"latest": version, "dependentPackages": dependent}
                    for name, version in latest.items()
                },
            ),
        )
        self.lock("0.0.59")
        env = {**os.environ, "ROOT": str(root), "PATH": f"{root / 'bin'}:{os.environ['PATH']}"}
        self.update = Update(Workspace(root), Shell(root, env=env), Output())

    def lock(self, version: str) -> None:
        (self.root / "next.lock").write_text(
            f"packages:\n\n  convex-test@{version}:\n    resolution: {{}}\n",
        )

    @property
    def calls(self) -> list[str]:
        return (self.root / "calls").read_text().splitlines()


@pytest.fixture
def checkout(tmp_path: Path) -> Checkout:
    return Checkout(tmp_path)


def test_ranges_move_where_they_are_declared_and_the_catalog_keeps_its_shape(
    checkout: Checkout,
) -> None:
    checkout.update.javascript()

    settings = Settings.open(checkout.root)
    assert settings.catalog == {
        "ws": "^8.22.0",
        "core": "npm:@scope/core@^1.0.0",
        "vite": "npm:@voidzero-dev/vite-plus-core@^0.3.0",
        "react": "~19.1.0",
        "convex-test": "^0.0.60",
        "local": "catalog:",
    }
    assert "  # A comment the update keeps." in settings.lines
    manifest = json.loads((checkout.root / "packages/app/package.json").read_text())
    assert manifest["dependencies"] == {"lucide-react": "^1.48.0", "ws": "catalog:"}
    assert manifest["devDependencies"] == {"react-native-web": "~0.21.0"}
    assert not any("--latest" in call for call in checkout.calls)


def test_a_patch_whose_package_kept_its_version_stays_as_it_was(checkout: Checkout) -> None:
    before = (checkout.root / "pnpm-workspace.yaml").read_text()
    (checkout.root / "outdated.json").write_text("{}")

    checkout.update.javascript()

    assert (checkout.root / "pnpm-workspace.yaml").read_text() == before
    assert checkout.calls == [
        "outdated --recursive --format json",
        " ".join(Update.INSTALL),
        " ".join(("update --recursive --no-save", *(f"!{name}" for name in Update.HELD))),
        " ".join(Update.INSTALL),
    ]


def test_a_moved_package_s_patch_is_rebased_and_keyed_by_its_new_exact_version(
    checkout: Checkout,
) -> None:
    checkout.lock("0.0.60")

    checkout.update.javascript()

    assert Settings.open(checkout.root).patches == {
        "convex-test@0.0.60": "patches/convex-test@0.0.60.patch",
    }
    assert sorted(path.name for path in (checkout.root / "patches").iterdir()) == [
        "convex-test@0.0.60.patch",
    ]
    assert any(call.startswith("patch convex-test@0.0.60 --edit-dir") for call in checkout.calls)


def test_a_patch_that_no_longer_applies_fails_naming_the_package_and_the_way_on(
    checkout: Checkout,
) -> None:
    checkout.lock("0.0.60")
    (checkout.root / "package/index.js").write_text("const index = true;\n")

    with pytest.raises(RefusalError, match=r"move convex-test from 0\.0\.59 to 0\.0\.60") as error:
        checkout.update.javascript()

    assert "pnpm patch convex-test@0.0.60" in str(error.value)
    assert (checkout.root / "patches/convex-test@0.0.59.patch").exists()
    assert not any(call.startswith("patch-commit") for call in checkout.calls)


def test_a_failed_install_puts_every_patch_entry_back(checkout: Checkout) -> None:
    (checkout.root / "next.lock").unlink()
    before = (checkout.root / "pnpm-workspace.yaml").read_text()
    (checkout.root / "outdated.json").write_text("{}")
    (checkout.root / "bin/pnpm").write_text(
        PNPM.replace("install|update) cp", "install|update) exit 1; cp"),
    )

    with pytest.raises(Exception, match="pnpm install"):
        checkout.update.javascript()

    assert (checkout.root / "pnpm-workspace.yaml").read_text() == before


@pytest.mark.parametrize(
    ("text", "moved"),
    [
        ("^1.2.3", "^2.0.0"),
        ("~1.2.3", "~2.0.0"),
        ("1.2.3", "2.0.0"),
        ("npm:@scope/core@^1.2.3", "npm:@scope/core@^2.0.0"),
    ],
)
def test_a_plain_range_keeps_its_operator_and_alias(text: str, moved: str) -> None:
    spec = Spec.decode(text)
    assert spec is not None
    assert spec.moved("2.0.0") == moved


@pytest.mark.parametrize("text", ["catalog:", "workspace:*", ">=54.0.0", "^1.0.0 || ^2.0.0"])
def test_a_range_the_update_does_not_own_is_left(text: str) -> None:
    assert Spec.decode(text) is None

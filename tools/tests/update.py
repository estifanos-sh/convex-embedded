import json
import os
import stat
from typing import TYPE_CHECKING

import pytest

from tool.commands.setup import Browser, Setup
from tool.commands.update import Scope, Update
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
  - demos/*

catalog:
  # A comment the update keeps.
  ws: ^8.21.0
  core: npm:@scope/core@^0.3.0
  vite: npm:@voidzero-dev/vite-plus-core@^0.3.0
  vite-plus: ^0.3.0
  vitest: ^4.1.11
  "@vitest/browser-playwright": ^4.1.11
  convex: ^1.46.0
  solid-js: ^1.9.0
  expo: ~54.0.34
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

# `pnpm` as far as `tool update` drives it: `outdated` reports, `view` answers vite-plus's pins,
# `install` and `update` resolve the lockfile the test staged, `exec expo install --fix` writes
# the SDK's react over `catalog:` as Expo does, `patch` extracts the staged package, and
# `patch-commit` writes the patch keyed by the bare name, as pnpm may.
PNPM = """#!/bin/sh
echo "$*" >> "$ROOT/calls"
case "$1" in
  outdated) cat "$ROOT/outdated.json"; exit 1 ;;
  view) cat "$ROOT/pins.json" ;;
  install|update) cp "$ROOT/next.lock" "$ROOT/pnpm-lock.yaml" ;;
  exec) cp "$ROOT/fixed.json" "$ROOT/demos/expo/package.json" ;;
  patch) mkdir -p "$4" && cp -R "$ROOT/package/." "$4" ;;
  patch-commit)
    cp "$ROOT/patches/convex-test@0.0.59.patch" "$ROOT/patches/convex-test.patch"
    printf 'patchedDependencies:\\n  convex-test: patches/convex-test.patch\\n' \\
      >> "$ROOT/pnpm-workspace.yaml" ;;
esac
"""

# What the rest of the run drives: each call recorded, `rustc` answering a sysroot whose
# rust-lld lacks libLLVM.
RECORDER = """#!/bin/sh
echo "$(basename "$0") $*" >> "$ROOT/calls"
case "$(basename "$0") $1" in
  "rustc --print") echo "$ROOT/sysroot" ;;
  "rustc -vV") printf 'rustc 1.0.0-nightly\\nhost: aarch64-apple-darwin\\n' ;;
esac
"""

LATEST = {
    "ws": ("8.22.0", "packages/app"),
    "@scope/core": ("1.0.0", "packages/app"),
    "@voidzero-dev/vite-plus-core": ("1.0.0", "packages/app"),
    "vite-plus": ("1.0.0", "packages/app"),
    "vitest": ("5.0.0", "packages/app"),
    "convex": ("1.47.0", "packages/app", "demos/expo"),
    "solid-js": ("1.9.9", "demos/browser"),
    "expo": ("55.0.1", "demos/expo"),
    "react": ("19.3.0", "demos/expo"),
    "convex-test": ("0.0.60", "packages/app"),
    "lucide-react": ("1.48.0", "packages/app"),
    "react-native-web": ("0.21.3", "packages/app"),
    "zod": ("4.0.0", "demos/browser"),
}


def write(path: Path, data: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + "\n")


def executable(path: Path, text: str) -> None:
    path.write_text(text)
    path.chmod(path.stat().st_mode | stat.S_IXUSR)


class Checkout:
    """A workspace whose tools record each call and answer from staged files."""

    def __init__(self, root: Path) -> None:
        self.root = root
        (root / "bin").mkdir()
        executable(root / "bin/pnpm", PNPM)
        for name in ("cargo", "rustup", "rustc", "uv"):
            executable(root / "bin" / name, RECORDER)
        (root / "pnpm-workspace.yaml").write_text(WORKSPACE)
        (root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "nightly-2026-01-01"\n')
        (root / "sysroot/lib/rustlib/aarch64-apple-darwin/lib").mkdir(parents=True)
        (root / "sysroot/lib/libLLVM.dylib").write_text("")
        (root / "patches").mkdir()
        (root / "patches/convex-test@0.0.59.patch").write_text(PATCH)
        (root / "package").mkdir()
        (root / "package/index.js").write_text("const scan = true;\n")
        write(
            root / "packages/app/package.json",
            {
                "dependencies": {"lucide-react": "^0.577.0", "ws": "catalog:"},
                "devDependencies": {"react-native-web": "~0.21.0"},
            },
        )
        write(root / "demos/browser/package.json", {"dependencies": {"zod": "^3.0.0"}})
        expo = {"dependencies": {"expo": "catalog:", "react": "catalog:"}}
        write(root / "demos/expo/package.json", expo)
        write(root / "fixed.json", {"dependencies": {"expo": "catalog:", "react": "19.2.0"}})
        write(
            root / "demos/expo/node_modules/expo/bundledNativeModules.json",
            {"react": "19.2.0", "react-native-web": "~0.21.0"},
        )
        write(
            root / "pins.json",
            {
                "dependencies": {"vitest": "4.2.0", "@vitest/browser-playwright": "4.2.0"},
                "peerDependencies": {"@vitest/ui": "^4.2.0"},
            },
        )
        write(
            root / "outdated.json",
            {
                name: {
                    "latest": version,
                    "dependentPackages": [
                        {"name": where, "location": str(root / where)} for where in wheres
                    ],
                }
                for name, (version, *wheres) in LATEST.items()
            },
        )
        self.lock("0.0.59")
        (root / "pnpm-lock.yaml").write_text((root / "next.lock").read_text())
        env = {**os.environ, "ROOT": str(root), "PATH": f"{root / 'bin'}:{os.environ['PATH']}"}
        self.update = Update(Workspace(root), Shell(root, env=env), Output())
        self.after: list[str] = []

    def lock(self, version: str, playwright: str = "1.0.0") -> None:
        (self.root / "next.lock").write_text(
            f"packages:\n\n  convex-test@{version}:\n    resolution: {{}}\n"
            f"\n  playwright@{playwright}:\n    resolution: {{}}\n",
        )

    @property
    def calls(self) -> list[str]:
        return (self.root / "calls").read_text().splitlines()

    def run(self, monkeypatch: pytest.MonkeyPatch, *scopes: Scope) -> None:
        monkeypatch.setattr(self.update, "generate", lambda: self.after.append("generate"))
        monkeypatch.setattr(self.update, "notes", lambda *_: self.after.append("notes"))
        self.update.run(list(scopes) or None)

    @property
    def declared(self) -> dict[tuple[str, str], str]:
        """Every range the checkout declares, by where and name."""
        found = {
            ("catalog", name): value for name, value in Settings.open(self.root).catalog.items()
        }
        for path in sorted(self.root.glob("*/*/package.json")):
            data = json.loads(path.read_text())
            where = str(path.parent.relative_to(self.root))
            for section in Update.SECTIONS:
                for name, value in (data.get(section) or {}).items():
                    found[where, name] = value
        return found


@pytest.fixture
def checkout(tmp_path: Path) -> Checkout:
    return Checkout(tmp_path)


def test_ranges_move_where_they_are_declared_and_nothing_is_held(
    checkout: Checkout,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    checkout.run(monkeypatch)

    settings = Settings.open(checkout.root)
    assert settings.catalog == {
        "ws": "^8.22.0",
        "core": "npm:@scope/core@^1.0.0",
        "vite": "npm:@voidzero-dev/vite-plus-core@^1.0.0",
        "vite-plus": "^1.0.0",
        "vitest": "4.2.0",
        "@vitest/browser-playwright": "4.2.0",
        "convex": "^1.47.0",
        "solid-js": "^1.9.9",
        "expo": "~55.0.1",
        "react": "19.2.0",
        "convex-test": "^0.0.60",
        "local": "catalog:",
    }
    assert "  # A comment the update keeps." in settings.lines
    manifest = json.loads((checkout.root / "packages/app/package.json").read_text())
    assert manifest["dependencies"] == {"lucide-react": "^1.48.0", "ws": "catalog:"}
    assert manifest["devDependencies"] == {"react-native-web": "~0.21.3"}
    expo = json.loads((checkout.root / "demos/expo/package.json").read_text())
    assert expo["dependencies"] == {"expo": "catalog:", "react": "catalog:"}
    assert not any("--latest" in call for call in checkout.calls)
    assert "update --recursive --no-save" in checkout.calls
    assert checkout.after == ["generate", "notes"]


def test_the_scopes_partition_everything_the_full_run_moves(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def moved(checkout: Checkout, before: dict[tuple[str, str], str]) -> dict[str, str]:
        after = checkout.declared
        ranges = {f"{w} {n}": v for (w, n), v in after.items() if before.get((w, n)) != v}
        commands = {
            call
            for call in checkout.calls
            if call.split()[0] in {"cargo", "rustup", "uv"} or call.startswith(("view", "exec"))
        }
        steps = {f"step {step}" for step in checkout.after}
        links = {str(path) for path in checkout.root.glob("sysroot/lib/rustlib/*/lib/*")}
        return {**ranges, **dict.fromkeys(commands | steps | links, "")}

    def one(name: str, *scopes: Scope) -> dict[str, str]:
        (tmp_path / name).mkdir()
        checkout = Checkout(tmp_path / name)
        before = checkout.declared
        checkout.run(monkeypatch, *scopes)
        return {
            key.replace(str(checkout.root), "<root>"): value
            for key, value in moved(checkout, before).items()
        }

    full = one("full")
    parts = [one(scope.value, scope) for scope in Scope]

    moves = [key for part in parts for key in part if not key.startswith("step ")]
    assert len(moves) == len(set(moves)), "a move made by two scopes"
    merged = {key: value for part in parts for key, value in part.items()}
    assert merged == full
    assert {key for key in full if not key.startswith("step ")} >= {
        "catalog vitest",
        "catalog expo",
        "catalog solid-js",
        "catalog convex",
        "demos/browser zod",
        "packages/app lucide-react",
        "uv lock --upgrade",
        "cargo update",
        "<root>/sysroot/lib/rustlib/aarch64-apple-darwin/lib/libLLVM.dylib",
    }


def test_a_new_nightly_links_libllvm_where_rust_lld_looks(
    checkout: Checkout,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    checkout.run(monkeypatch, Scope.RUST)

    link = checkout.root / "sysroot/lib/rustlib/aarch64-apple-darwin/lib/libLLVM.dylib"
    assert link.is_symlink()
    assert link.resolve() == (checkout.root / "sysroot/lib/libLLVM.dylib").resolve()
    assert "nightly-2026-01-01" not in (checkout.root / "rust-toolchain.toml").read_text()


def test_playwright_moving_installs_its_browsers(
    checkout: Checkout,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    installed: list[object] = []
    monkeypatch.setattr(Setup, "run", lambda _, **options: installed.append(options))
    checkout.run(monkeypatch, Scope.PACKAGE)
    assert installed == []

    checkout.lock("0.0.59", playwright="2.0.0")
    checkout.run(monkeypatch, Scope.PACKAGE)
    assert installed == [{"browsers": [Browser.CHROMIUM, Browser.WEBKIT]}]


def test_a_patch_whose_package_kept_its_version_stays_as_it_was(checkout: Checkout) -> None:
    before = (checkout.root / "pnpm-workspace.yaml").read_text()
    (checkout.root / "outdated.json").write_text("{}")
    (checkout.root / "pins.json").write_text("{}")

    checkout.update.javascript(frozenset({Scope.PACKAGE}))

    assert (checkout.root / "pnpm-workspace.yaml").read_text() == before
    assert checkout.calls == [
        "outdated --recursive --format json",
        "view vite-plus@0.3.0 dependencies optionalDependencies peerDependencies --json",
        " ".join(Update.INSTALL),
        "update --recursive --no-save --filter !./demos/**",
        " ".join(Update.INSTALL),
    ]


def test_a_moved_package_s_patch_is_rebased_and_keyed_by_its_new_exact_version(
    checkout: Checkout,
) -> None:
    checkout.lock("0.0.60")

    checkout.update.javascript(frozenset(Scope))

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
        checkout.update.javascript(frozenset(Scope))

    assert "pnpm patch convex-test@0.0.60" in str(error.value)
    assert (checkout.root / "patches/convex-test@0.0.59.patch").exists()
    assert not any(call.startswith("patch-commit") for call in checkout.calls)


def test_a_failed_install_puts_every_patch_entry_back(checkout: Checkout) -> None:
    (checkout.root / "next.lock").unlink()
    before = (checkout.root / "pnpm-workspace.yaml").read_text()
    (checkout.root / "outdated.json").write_text("{}")
    (checkout.root / "pins.json").write_text("{}")
    (checkout.root / "bin/pnpm").write_text(
        PNPM.replace("install|update) cp", "install|update) exit 1; cp"),
    )

    with pytest.raises(Exception, match="pnpm install"):
        checkout.update.javascript(frozenset(Scope))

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

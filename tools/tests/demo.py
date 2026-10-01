import os
import stat
from typing import TYPE_CHECKING

import pytest

from tool.commands import test as lanes
from tool.commands.build import Build
from tool.commands.demo import Action, App, Demo
from tool.commands.setup import Browser, Setup
from tool.core.budget import LEASE
from tool.core.deployments import LEASED
from tool.core.dist import HELD
from tool.core.error import MissingError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tree import Tree
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


class Checkout:
    """A checkout whose `vp` only records each call as `<directory> <arguments>`."""

    def __init__(self, root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        self.root = root
        self.calls = root / "calls"
        vp = root / "vp"
        vp.write_text(f'#!/bin/sh\necho "$(basename "$PWD") $*" >> {self.calls}\n')
        vp.chmod(vp.stat().st_mode | stat.S_IXUSR)
        for directory in ("packages/embedded", "demos/expo", "demos/browser/vite"):
            (root / directory).mkdir(parents=True)
        monkeypatch.setenv("CONVEX_EMBEDDED_VP", str(vp))
        for name in ("VITE_CONVEX_URL", "CONVEX_URL", "EXPO_PUBLIC_CONVEX_URL"):
            monkeypatch.delenv(name, raising=False)
        self.workspace = Workspace(root)
        self.shell = Shell(root, env=dict(os.environ))

    @property
    def recorded(self) -> list[str]:
        return self.calls.read_text().splitlines() if self.calls.exists() else []


@pytest.fixture
def checkout(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Checkout:
    return Checkout(tmp_path, monkeypatch)


def demo(checkout: Checkout, action: str, app: str | None) -> None:
    Demo(checkout.workspace, checkout.shell, Output()).run(
        Action(action),
        None if app is None else App(app),
    )


def test_exporting_the_expo_demo_builds_the_package_then_bundles_each_platform(
    checkout: Checkout,
) -> None:
    demo(checkout, "export", "expo")
    assert checkout.recorded == [
        "embedded run build:ts",
        "expo exec expo export --platform ios --output-dir dist/ios",
        "expo exec expo export --platform android --output-dir dist/android",
    ]


def test_building_the_browser_demo_builds_the_package_then_bundles_it(checkout: Checkout) -> None:
    demo(checkout, "build", None)
    assert checkout.recorded == ["embedded run build:ts", "vite build"]


def test_an_action_a_demo_lacks_is_refused(checkout: Checkout) -> None:
    with pytest.raises(MissingError, match="export action for the browser demo"):
        demo(checkout, "export", "browser")
    assert checkout.recorded == []


def test_setup_for_ci_installs_only_the_named_browsers_with_their_dependencies(
    checkout: Checkout,
) -> None:
    Setup(checkout.workspace, checkout.shell, Output()).run(
        browsers=[Browser.CHROMIUM, Browser.WEBKIT],
        yes=True,
    )
    assert checkout.recorded == ["embedded exec playwright install --with-deps chromium webkit"]
    assert not checkout.workspace.env_path.exists()


def test_a_lane_that_requires_a_deployment_fails_before_running_without_one(
    checkout: Checkout,
) -> None:
    with pytest.raises(MissingError, match="deployment URL"):
        lanes.Test(checkout.workspace, checkout.shell, Output()).run(
            lanes.Lane.BROWSER,
            require_deployment=True,
        )
    assert checkout.recorded == []


def test_the_demo_lane_builds_the_wasm_before_it_bundles_the_demo(
    checkout: Checkout,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    def wasm(_: Build, **__: bool) -> Path:
        with checkout.calls.open("a") as calls:
            calls.write("wasm build\n")
        return checkout.root / "index.wasm"

    monkeypatch.setattr(Build, "wasm", wasm)
    shell = checkout.shell.with_env(
        {
            "CONVEX_EMBEDDED_HOSTED": "local",
            "CONVEX_EMBEDDED_BUDGET_DIR": str(checkout.root / "budget"),
            **dict.fromkeys((LEASE, "MAKEFLAGS", HELD, LEASED, Tree.HELD)),
        },
    )
    lanes.Test(checkout.workspace, shell, Output()).run(lanes.Lane.DEMO)
    recorded = checkout.recorded
    assert recorded[:3] == ["wasm build", "embedded run build:ts", "vite build"]

"""Keeps every test off the machine-wide budget and dev lease that real lanes hold."""

import os
import signal
from typing import TYPE_CHECKING

import pytest

from tool.core.budget import COMMAND, LEASE, Budget
from tool.core.deployments import LEASED
from tool.core.dist import HELD
from tool.core.tree import Tree

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

# What a `tool` process running these tests may hand down beside the project's own variables: a
# held slot, lease or lock, and the machine's jobserver.
INHERITED = (
    LEASE,
    COMMAND,
    LEASED,
    HELD,
    Tree.HELD,
    "MAKEFLAGS",
    "CARGO_MAKEFLAGS",
)


@pytest.fixture(autouse=True)
def private_budget(
    tmp_path_factory: pytest.TempPathFactory,
    monkeypatch: pytest.MonkeyPatch,
) -> Iterator[Path]:
    """Point the budget, its jobserver and the dev lease at a directory of this test's own."""
    directory = tmp_path_factory.mktemp("machine") / "budget"
    # A landing's child validate runs these tests with its own settings (`CONVEX_EMBEDDED_LANDING`
    # among them), so none of the project's variables reaches a test unless it sets it.
    for name in [*INHERITED, *(name for name in os.environ if name.startswith("CONVEX_EMBEDDED_"))]:
        monkeypatch.delenv(name, raising=False)
    monkeypatch.setenv("CONVEX_EMBEDDED_BUDGET_DIR", str(directory))
    yield directory
    if directory.exists() and (owner := Budget.open(os.environ).jobserver.owner) is not None:
        os.kill(owner.pid, signal.SIGTERM)

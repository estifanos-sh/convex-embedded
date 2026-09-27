"""The checkout's built package, which builds write and test runs read.

`tool generate`, `tool build` and `vp pack` rewrite `dist/` (the native addon and the WASM
artifact among it) in place, so a build under a running test run swaps the artifact that run
loaded. A build takes `dist.lock` exclusively and a test run takes it shared, both in the
checkout's own scratch directory, so the two serialize per checkout and lanes never wait on each
other. `dist-gate.lock` gives a waiting build priority over test runs that start after it.
"""

from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.core.hold import Hold

if TYPE_CHECKING:
    from tool.core.workspace import Workspace

HELD = "CONVEX_EMBEDDED_ARTIFACTS"


@dataclass(frozen=True, slots=True)
class Dist(Hold):
    @classmethod
    def open(cls, workspace: Workspace) -> Dist:
        return cls(
            workspace.scratch / "dist.lock",
            workspace.scratch / "dist-gate.lock",
            HELD,
            "the test runs and builds",
            "a build",
        )

from dataclasses import dataclass, field
import re
from typing import TYPE_CHECKING, override

from tool.commands.laws import Laws
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.meter import Meter
    from tool.core.shell import Arg, Env


@dataclass(frozen=True, slots=True)
class Runs(Shell):
    """A shell that records what it is asked to run, and where, and runs nothing."""

    calls: list[tuple[list[str], Path | None]] = field(default_factory=list)

    @override
    def run(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
        tty: bool = False,
        meter: Meter | None = None,
    ) -> int:
        self.calls.append(([str(arg) for arg in args], cwd))
        return 0


def _laws(tmp_path: Path) -> tuple[Laws, Runs]:
    shell = Runs(tmp_path, {})
    return Laws(Workspace(tmp_path), shell, Output()), shell


def test_the_lane_pass_runs_every_law_and_every_scaling_law_in_both_languages(
    tmp_path: Path,
) -> None:
    laws, shell = _laws(tmp_path)
    laws.lane()
    assert [argv for argv, _ in shell.calls] == [argv for _, argv, _, _ in laws.properties()]
    assert [cwd for _, cwd in shell.calls] == [
        tmp_path,
        tmp_path / "packages/embedded",
        tmp_path,
        tmp_path / "packages/embedded",
    ]
    assert [scales for *_, scales in laws.properties()] == [False, False, True, True]


def test_the_scaling_filters_select_tests_named_as_every_scaling_law_is(tmp_path: Path) -> None:
    laws, _ = _laws(tmp_path)
    rust = laws.rust_scaling
    expression = rust[rust.index("-E") + 1]
    pattern = re.fullmatch(r"test\(/(.*)/\)", expression)
    assert pattern is not None
    selected = re.compile(pattern.group(1))
    assert selected.search("cost::marks::a_rich_text_renders_as_it_scales")
    assert not selected.search("cost::marks::a_rich_text_renders_as_it_scales_twice")
    typescript = laws.typescript_scaling
    name = re.compile(typescript[typescript.index("--testNamePattern") + 1])
    assert name.search("a keystroke's diff spends work linear in the text as it scales")
    assert not name.search("a keystroke's diff spends work linear in the text")
    projects = [typescript[at + 1] for at, arg in enumerate(typescript) if arg == "--project"]
    assert projects == list(Laws.SCALING_PROJECTS)

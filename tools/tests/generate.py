from typing import TYPE_CHECKING

from tool.commands.generate import Generate
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    import pytest


def test_codegen_runs_only_when_its_inputs_changed(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    (tmp_path / "packages/embedded/src/component/_generated").mkdir(parents=True)
    runs: list[str] = []
    key = ["one"]
    monkeypatch.setattr(Generate, "inputs", lambda *_: key[0])
    monkeypatch.setattr(Generate, "component", lambda *_: runs.append(key[0]))
    shell = Shell(tmp_path)
    generate = Generate(Workspace(tmp_path), shell, Output())

    assert generate.api(shell)
    assert not generate.api(shell)
    key[0] = "two"
    assert generate.api(shell)
    assert runs == ["one", "two"]

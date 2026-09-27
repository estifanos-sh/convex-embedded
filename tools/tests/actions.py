from typing import TYPE_CHECKING

from tool.core.output import Output
from tool.release.actions import Actions

if TYPE_CHECKING:
    from pathlib import Path


def test_outputs_and_summary_append_to_the_files_actions_reads(tmp_path: Path) -> None:
    outputs, summary = tmp_path / "output", tmp_path / "summary"
    outputs.write_text("earlier=1\n")
    actions = Actions(outputs, summary, Output())
    actions.write({"sha": "abc", "tag": "v1.0.0"})
    actions.describe("## Preview\n")
    assert outputs.read_text() == "earlier=1\nsha=abc\ntag=v1.0.0\n"
    assert summary.read_text() == "## Preview\n"


def test_outside_actions_nothing_is_written(tmp_path: Path) -> None:
    Actions(None, None, Output()).write({"sha": "abc"})
    assert list(tmp_path.iterdir()) == []

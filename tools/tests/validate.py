from typing import TYPE_CHECKING

from repo import Repo

from tool.commands.validate import Validate
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path


def test_a_lane_is_done_only_once_rustfmt_and_clippy_pass(tmp_path: Path) -> None:
    validate = Validate(Workspace(tmp_path), Shell(tmp_path, output=Output()), Output())

    assert {"fmt", "clippy"} <= validate.changed().keys()


def test_a_rust_test_change_rekeys_rustfmt(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    test = repo.root / "crates/storage/tests/store.rs"
    test.parent.mkdir(parents=True)
    test.write_text("#[test] fn t() {}")
    validate = Validate(Workspace(repo.root), Shell(repo.root, repo.env, output=Output()), Output())

    before = validate.key("fmt")
    test.write_text("#[test]   fn t() {}")
    assert validate.key("fmt") != before

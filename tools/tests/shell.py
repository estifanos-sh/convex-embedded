import contextlib
import os
import sys
from typing import TYPE_CHECKING

from tool.core.output import Output
from tool.core.screen import Screen
from tool.core.shell import Shell

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

# The child reports whether its standard input is `/dev/null`: a prompt there reads end-of-file
# at once instead of waiting on a terminal nobody watches.
PROBE = "import os\nprint(os.fstat(0).st_rdev == os.stat('/dev/null').st_rdev)\n"


@contextlib.contextmanager
def _answerable() -> Iterator[None]:
    """Give this process a standard input a child could wait on, as a terminal is."""
    saved = os.dup(0)
    read, write = os.pipe()
    os.dup2(read, 0)
    try:
        yield
    finally:
        os.dup2(saved, 0)
        for descriptor in (saved, read, write):
            os.close(descriptor)


def _shell(tmp_path: Path) -> Shell:
    sink = tmp_path / "screen"
    screen = Screen({}, out=sink.open("w"), err=sink.open("a"))
    return Shell(tmp_path, dict(os.environ), output=Output(screen), logs=tmp_path / "logs")


def test_a_logged_command_never_reads_the_terminal(tmp_path: Path) -> None:
    shell = _shell(tmp_path)
    with _answerable():
        shell.run(sys.executable, "-c", PROBE)
    [log] = (tmp_path / "logs").iterdir()
    assert log.read_text().splitlines()[-1] == "True"


def test_a_captured_command_never_reads_the_terminal(tmp_path: Path) -> None:
    with _answerable():
        assert _shell(tmp_path).read(sys.executable, "-c", PROBE).strip() == "True"

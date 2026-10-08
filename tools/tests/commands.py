import inspect
import shlex
import subprocess
import sys
from typing import TYPE_CHECKING

import pytest

from tool.cli import main
from tool.core.commands import Commands
from tool.core.session import Session

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.command import Command

# The width a summary may take so `tool --help` lists it on one line of an 80-column terminal,
# beside its indent and the longest command name.
SUMMARY = 62
# An example's command and what it does share one line of the help's epilog.
EXAMPLE = 74
TERMINAL = 80


def _help(capsys: pytest.CaptureFixture[str], *argv: str) -> str:
    with pytest.raises(SystemExit) as exited:
        main([*argv, "--help"])
    assert exited.value.code == 0
    return capsys.readouterr().out


@pytest.fixture(params=list(Commands.COMMANDS))
def command(request: pytest.FixtureRequest) -> type[Command]:
    return Commands.load(request.param)


def test_every_command_says_what_it_does_in_one_short_line(command: type[Command]) -> None:
    assert command.name in Commands.COMMANDS
    assert "\n" not in command.summary
    assert len(command.summary) <= SUMMARY, command.summary
    assert command.panel


def test_every_command_shows_examples_that_fit_a_line(command: type[Command]) -> None:
    assert command.examples, f"{command.name} has no examples"
    width = max(len(line) for line, _ in command.examples)
    for line, what in command.examples:
        assert line.startswith("tool ")
        assert width + 2 + len(what) <= EXAMPLE, line


def test_every_verb_says_what_it_does(command: type[Command]) -> None:
    for verb in command.verbs:
        doc = inspect.getdoc(getattr(command, verb)) or ""
        assert doc, f"{command.name} {verb} has no help"
        assert len(doc.splitlines()[0]) <= SUMMARY + 10


def test_the_top_help_lists_every_command_once_under_its_panel(
    capsys: pytest.CaptureFixture[str],
) -> None:
    shown = _help(capsys)
    for name in Commands.COMMANDS:
        command = Commands.load(name)
        assert command.summary in shown
        assert f"\n {command.panel}\n" in shown
    # A summary a narrow column would wrap reads as two commands.
    assert all(len(line) <= TERMINAL for line in shown.splitlines())


def test_every_command_help_renders_its_usage_and_examples(
    command: type[Command],
    capsys: pytest.CaptureFixture[str],
) -> None:
    shown = _help(capsys, command.name)
    assert f"Usage  tool {command.name}" in shown
    assert "Examples" in shown
    assert command.examples[0][0] in shown


def test_a_greedy_option_takes_every_word_up_to_the_next_option() -> None:
    spread = Commands.spread(
        ["validate", "--no-deploy", "--only", "install", "generate", "--no-cache"],
        ("--only", "--skip"),
    )
    assert spread == [
        "validate",
        "--no-deploy",
        "--only",
        "install",
        "--only",
        "generate",
        "--no-cache",
    ]
    assert Commands.spread(["validate", "nightly", "--skip", "deploy"], ("--skip",)) == [
        "validate",
        "nightly",
        "--skip",
        "deploy",
    ]


def test_a_command_that_hands_nothing_on_refuses_words_after_the_separator() -> None:
    Session.refuse(Commands.load("test"), ("-p", "merge"))
    with pytest.raises(Exception, match="none after"):
        Session.refuse(Commands.load("budget"), ("-p",))


def test_a_mistyped_choice_names_every_choice(capsys: pytest.CaptureFixture[str]) -> None:
    with pytest.raises(SystemExit) as exited:
        main(["test", "unti"])
    assert exited.value.code == 2  # noqa: PLR2004 -- a usage error
    shown = capsys.readouterr().err
    assert "'unti' is not one of" in shown
    assert "'unit'" in shown


def test_running_one_command_imports_only_that_command() -> None:
    probe = (
        "import sys\n"
        "from tool.cli import main\n"
        "try:\n"
        "    main(['budget'])\n"
        "except SystemExit:\n"
        "    pass\n"
        "print(sorted(m for m in sys.modules if m.startswith('tool.commands.')))\n"
    )
    found = subprocess.run(
        [sys.executable, "-c", probe],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.splitlines()[-1]
    assert found == "['tool.commands.budget']"


def test_off_a_terminal_the_header_spends_no_process(
    capsys: pytest.CaptureFixture[str],
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    # A held slot costs `lsof` to name its holder; this measures the header alone.
    monkeypatch.setenv("CONVEX_EMBEDDED_BUDGET_DIR", str(tmp_path))
    spawned: list[object] = []
    monkeypatch.setattr(subprocess, "Popen", lambda *args, **_: spawned.append(args))
    with pytest.raises(SystemExit) as exited:
        main(["budget"])
    assert exited.value.code == 0
    assert spawned == []
    assert "slots" in capsys.readouterr().out


# Every spelling a workflow in .github/workflows runs, with its shell values filled in.
WORKFLOWS = (
    "build mobile eas",
    "build mobile verify",
    "build native",
    "build ts",
    "build wasm",
    "check contract",
    "check contract ts dead rust",
    "check ts dead rust",
    "demo export expo",
    "release build-version --version 1.2.0",
    "release digest artifacts/convex-embedded.tgz",
    "release gate",
    "release pack artifacts release",
    "release pack-platforms artifacts release",
    "release platforms",
    "release prepare --version 1.2.0",
    "release preview artifacts --sha abc",
    "release published-readme @estifanos-sh/convex-embedded@1.2.0",
    "release qualify artifacts/convex-embedded.tgz release",
    (
        "release resolve artifacts/convex-embedded.tgz release --tag v1.2.0 --version 1.2.0 "
        "--digest abc"
    ),
    "release source release --expect abc",
    "release source release --tag v1.2.0",
    "release stage artifacts/convex-embedded.tgz publish --digest abc",
    "release stage-platforms artifacts publish/native --version 1.2.0",
    "release tag --tag v1.2.0 --expect abc --assembled abc --digest abc",
    "release verify-platforms release",
    "setup --browsers chromium",
    "setup --browsers chromium webkit",
    "test browser --built --file tests/browser/runtime.ts --name 'truncates|reopens'",
    "test browser --built --file tests/browser/stress.ts --file tests/browser/memory.ts",
    "test browser --require-deployment",
    "test bun",
    "test demo --require-deployment",
    "test expo",
    "test mobile android",
    "test mobile ios",
    "test rust",
    "test rust -- --release --run-ignored only -E 'package(storage) & binary(cost)'",
    "test rust -- -E 'package(storage) & binary(store) & test(/^migration::/)'",
    "test unit --file tests/unit/expo.ts",
    "validate --no-deploy --only install generate contract fmt check shape py dead",
)


@pytest.mark.parametrize("line", WORKFLOWS)
def test_every_workflow_spelling_parses(
    line: str,
    monkeypatch: pytest.MonkeyPatch,
    tmp_path: Path,
) -> None:
    # The artifacts a release job downloads before it runs these.
    (tmp_path / "artifacts").mkdir()
    (tmp_path / "artifacts/convex-embedded.tgz").touch()
    monkeypatch.chdir(tmp_path)
    ran: list[tuple[str, str, dict[str, object], tuple[str, ...]]] = []

    def record(
        _: Session,
        command: type[Command],
        verb: str,
        values: dict[str, object],
        extra: tuple[str, ...],
    ) -> None:
        ran.append((command.name, verb, values, extra))

    monkeypatch.setattr(Session, "run", record)
    with pytest.raises(SystemExit) as exited:
        main(shlex.split(line))
    assert exited.value.code == 0
    [(name, _, values, extra)] = ran
    assert name == line.split(maxsplit=1)[0]
    if " -- " in line:
        assert extra == tuple(shlex.split(line.split(" -- ", 1)[1]))
    if "--only" in line:
        assert values["only"] == [
            "install",
            "generate",
            "contract",
            "fmt",
            "check",
            "shape",
            "py",
            "dead",
        ]
    if line.startswith("setup --browsers chromium webkit"):
        assert values["browsers"] == ["chromium", "webkit"]


def test_a_sigterm_while_a_command_runs_unwinds_as_an_interrupt() -> None:
    import os  # noqa: PLC0415 -- this law alone signals the process
    import signal  # noqa: PLC0415 -- this law alone signals the process

    previous = signal.getsignal(signal.SIGTERM)
    unwound = []
    try:
        with Commands.interruptible():
            try:
                os.kill(os.getpid(), signal.SIGTERM)
            finally:
                unwound.append("finally")
    except KeyboardInterrupt:
        unwound.append("interrupted")
    assert unwound == ["finally", "interrupted"]
    assert signal.getsignal(signal.SIGTERM) == previous

from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError, MissingError

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from tool.core.shell import Process, Shell


@dataclass(frozen=True, slots=True)
class Emulator:
    """One Android emulator a run uses, and the process this run started for it, if any.

    Only an emulator the run started is stopped, by the pid it recorded. Every wait is an event:
    `adb wait-for-device`, then the device's `sys.boot_completed` property, and a run ends when
    the app logs its last line.
    """

    MARK: ClassVar[str] = "convex-embedded-diagnostics"
    # React Native writes a release build's `console.log` under this logcat tag.
    TAG: ClassVar[str] = "ReactNativeJS"
    # The runtime logs a process's uncaught exception under this one, before the process dies.
    CRASH: ClassVar[str] = "AndroidRuntime"

    shell: Shell
    adb: Path
    serial: str
    process: Process | None

    @classmethod
    def open(cls, shell: Shell, sdk: Path, log: Path) -> Emulator:
        """Return a booted emulator: one already running, else the first AVD booted headless."""
        adb = sdk / "platform-tools/adb"
        running = cls.serials(shell, adb)
        if running:
            return cls(shell, adb, running[0], None)
        binary = sdk / "emulator/emulator"
        avds = [line for line in shell.read(binary, "-list-avds").splitlines() if line.strip()]
        if not avds:
            raise MissingError(
                what="an Android virtual device",
                fix="create one with avdmanager; tool installs no system software",
            )
        process = shell.spawn(
            binary,
            "-avd",
            avds[0],
            "-no-window",
            "-no-audio",
            "-no-boot-anim",
            "-no-snapshot-save",
            "-gpu",
            "swiftshader_indirect",
            log=log,
        )
        try:
            shell.run(
                adb,
                "wait-for-device",
                "shell",
                'while [ "$(getprop sys.boot_completed)" != "1" ]; do sleep 1; done',
            )
            serials = cls.serials(shell, adb)
        except BaseException:
            process.terminate()
            process.wait()
            raise
        emulator = cls(shell, adb, serials[0] if serials else "", process)
        if not serials:
            emulator.close()
            raise FailureError(what="the emulator's boot", detail="adb lists no emulator")
        return emulator

    @staticmethod
    def serials(shell: Shell, adb: Path) -> list[str]:
        """Return the serials of the emulators adb lists as ready."""
        listed = shell.read(adb, "devices").splitlines()[1:]
        return [
            parts[0]
            for parts in (line.split() for line in listed)
            if parts[1:] == ["device"] and parts[0].startswith("emulator-")
        ]

    def diagnose(self, apk: Path, package: str, log: Path) -> tuple[list[object], list[str]]:
        """Install `apk`, launch it, and return the rows and errors it logs until it is done.

        The log is cleared and streamed from before the launch, so no line is missed; the stream
        and the app are stopped however the run ends.
        """
        shell, adb, serial = self.shell, self.adb, self.serial
        shell.run(adb, "-s", serial, "install", "-r", apk)
        shell.run(adb, "-s", serial, "logcat", "-c")
        stream = shell.spawn(
            adb,
            "-s",
            serial,
            "logcat",
            "-v",
            "raw",
            f"{self.TAG}:I",
            f"{self.CRASH}:E",
            "*:S",
            log=log,
            piped=True,
        )
        try:
            shell.run(
                adb,
                "-s",
                serial,
                "shell",
                "am",
                "start",
                "-W",
                "-n",
                f"{package}/.MainActivity",
            )
            return self.rows(stream)
        finally:
            stream.terminate()
            stream.wait()
            shell.run(adb, "-s", serial, "shell", "am", "force-stop", package, check=False)

    def rows(self, stream: Process) -> tuple[list[object], list[str]]:
        """Return the rows and the workload errors the app logged, once it logs `done`.

        The app's death ends the run too: its uncaught exception is the last thing it logs.
        """
        rows: list[object] = []
        errors: list[str] = []
        for line in self.lines(stream):
            if "FATAL EXCEPTION" in line:
                crash = [line, *(next(self.lines(stream), "") for _ in range(2))]
                raise FailureError(what="the diagnostics app", detail="\n".join(crash))
            if self.MARK not in line:
                continue
            text = line.split(self.MARK, 1)[1].strip()
            if text == "done":
                return rows, errors
            if text.startswith("error"):
                errors.append(text.removeprefix("error").strip())
            else:
                rows.append(json.loads(text))
        raise FailureError(what="the diagnostics run", detail="the device's log ended first")

    def lines(self, stream: Process) -> Iterator[str]:
        """Yield each line the log streams."""
        if stream.stdout is None:
            return
        for raw in stream.stdout:
            yield raw.decode(errors="replace").strip()

    def close(self) -> None:
        """Stop the emulator by the pid this run recorded, when this run started it."""
        if self.process is not None:
            self.process.terminate()
            self.process.wait()

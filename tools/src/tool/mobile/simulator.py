from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError, MissingError

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from tool.core.shell import Process, Shell


@dataclass(frozen=True, slots=True)
class Simulator:
    """One iOS simulator a run uses, and whether the run booted it, so it shuts down only those.

    Every wait is an event: `bootstatus` returns once the device has booted, and a run ends when
    the app logs its last line.
    """

    MARK: ClassVar[str] = "convex-embedded-diagnostics"

    shell: Shell
    udid: str
    booted: bool

    @classmethod
    def open(cls, shell: Shell) -> Simulator:
        """Return a booted iPhone simulator, booting the first available one when none is."""
        listed = json.loads(shell.read("xcrun", "simctl", "list", "devices", "available", "-j"))
        phones = [
            device
            for devices in listed.get("devices", {}).values()
            for device in devices
            if str(device.get("name", "")).startswith("iPhone")
        ]
        if not phones:
            raise MissingError(
                what="an available iPhone simulator",
                fix="add one in Xcode; tool installs no system software",
            )
        running = next((device for device in phones if device.get("state") == "Booted"), None)
        if running is not None:
            return cls(shell, str(running["udid"]), booted=False)
        udid = str(phones[0]["udid"])
        shell.run("xcrun", "simctl", "boot", udid)
        simulator = cls(shell, udid, booted=True)
        try:
            shell.run("xcrun", "simctl", "bootstatus", udid)
        except BaseException:
            simulator.close()
            raise
        return simulator

    def diagnose(self, app: Path, bundle: str, log: Path) -> tuple[list[object], list[str]]:
        """Install `app`, launch it, and return the rows and errors it logs until it is done.

        The device's log streams from before the launch, so no line is missed; the stream and the
        app are stopped however the run ends.
        """
        shell = self.shell
        shell.run("xcrun", "simctl", "install", self.udid, app)
        stream = shell.spawn(
            "xcrun",
            "simctl",
            "spawn",
            self.udid,
            "log",
            "stream",
            "--style",
            "ndjson",
            "--level",
            "debug",
            "--predicate",
            f'eventMessage CONTAINS "{self.MARK}"',
            log=log,
            piped=True,
        )
        try:
            shell.run("xcrun", "simctl", "launch", "--terminate-running-process", self.udid, bundle)
            return self.rows(stream)
        finally:
            stream.terminate()
            stream.wait()
            shell.run("xcrun", "simctl", "terminate", self.udid, bundle, check=False)

    def rows(self, stream: Process) -> tuple[list[object], list[str]]:
        """Return the rows and the workload errors the app logged, once it logs `done`."""
        rows: list[object] = []
        errors: list[str] = []
        for message in self.messages(stream):
            text = message.split(self.MARK, 1)[1].strip()
            if text == "done":
                return rows, errors
            if text.startswith("error"):
                errors.append(text.removeprefix("error").strip())
            else:
                rows.append(json.loads(text))
        raise FailureError(what="the diagnostics run", detail="the device's log ended first")

    def messages(self, stream: Process) -> Iterator[str]:
        """Yield each logged message that carries `MARK`."""
        if stream.stdout is None:
            return
        for line in stream.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            message = event.get("eventMessage") if isinstance(event, dict) else None
            if isinstance(message, str) and self.MARK in message:
                yield message

    def close(self) -> None:
        """Shut the simulator down when this run booted it."""
        if self.booted:
            self.shell.run("xcrun", "simctl", "shutdown", self.udid, check=False)

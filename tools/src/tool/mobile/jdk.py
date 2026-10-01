import contextlib
import os
from pathlib import Path
import re
import sys
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import ToolError

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Jdk:
    """The JDK the Android Gradle build runs on, chosen by `tool` whatever the default Java is.

    Gradle refuses a JDK newer than it knows, so the build takes `MAJOR` and never the shell's
    `java`. `JAVA_HOME` wins when it names that major; otherwise `java_home -v`, then Homebrew.
    """

    MAJOR: ClassVar[int] = 17
    HOMEBREW: ClassVar[tuple[Path, ...]] = (
        Path("/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"),
        Path("/usr/local/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home"),
    )
    VERSION: ClassVar[re.Pattern[str]] = re.compile(r'^JAVA_VERSION="(?:1\.)?(\d+)', re.MULTILINE)

    def __init__(self, shell: Shell) -> None:
        self.shell = shell

    @property
    def home(self) -> Path | None:
        """Return the first candidate home whose `release` names `MAJOR`, or `None`."""
        return next((home for home in self.candidates() if self.major(home) == self.MAJOR), None)

    @property
    def env(self) -> dict[str, str]:
        """Return `JAVA_HOME` and a `PATH` led by its `bin`, or nothing when no home is found."""
        home = self.home
        if home is None:
            return {}
        path = os.pathsep.join([str(home / "bin"), self.shell.env.get("PATH", "")])
        return {"JAVA_HOME": str(home), "PATH": path}

    def candidates(self) -> list[Path]:
        found = [Path(home)] if (home := self.shell.env.get("JAVA_HOME")) else []
        if sys.platform == "darwin":
            # java_home answers its newest JDK when none matches, so its answer is checked too.
            with contextlib.suppress(ToolError, OSError):
                found.append(
                    Path(self.shell.read("/usr/libexec/java_home", "-v", str(self.MAJOR)).strip()),
                )
        return [*found, *self.HOMEBREW]

    def major(self, home: Path) -> int | None:
        try:
            release = (home / "release").read_text()
        except OSError:
            return None
        version = self.VERSION.search(release)
        return None if version is None else int(version[1])

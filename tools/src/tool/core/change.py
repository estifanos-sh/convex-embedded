from typing import TYPE_CHECKING

from tool.core.error import MissingError

if TYPE_CHECKING:
    from tool.core.shell import Shell


class Change:
    """The jj change a checkout's working copy is on, as a header names it."""

    TEMPLATE = 'change_id.short(8) ++ " " ++ description.first_line()'

    @classmethod
    def open(cls, shell: Shell) -> str:
        """Return `<change> <title>`, or "" outside a jj workspace.

        It reads the last snapshot (`--ignore-working-copy`), so it costs no working-copy scan.
        """
        try:
            found = shell.capture(
                "jj",
                "log",
                "--ignore-working-copy",
                "--no-graph",
                "--color",
                "never",
                "-r",
                "@",
                "-T",
                cls.TEMPLATE,
            )
        except MissingError, OSError:
            return ""
        return found.stdout.strip() if found.returncode == 0 else ""

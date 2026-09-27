from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from tool.core.task import Task


class Group:
    """Many small commands shown as one task: its note names the one running and counts the rest.

    Contract derivation runs a dozen sub-second compilers; a line each would bury what matters.
    """

    def __init__(self, task: Task) -> None:
        self.task = task
        self.finished = 0

    def doing(self, task: Task) -> None:
        self.task.update(f"{self.finished} done · {task.text}")

    def done(self, task: Task, /) -> None:
        self.finished += 1
        self.task.update(f"{self.finished} done" if task.ok else f"{task.label} failed")

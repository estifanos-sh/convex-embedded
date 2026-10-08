from dataclasses import dataclass, field
from typing import TYPE_CHECKING, override

from repo import Repo

from tool.commands.lane import Lane
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.workspace import Workspace

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.meter import Meter
    from tool.core.shell import Arg, Env


@dataclass(frozen=True, slots=True)
class Setup(Shell):
    """A shell that runs jj and records every other command a lane's setup would run."""

    ran: list[tuple[Path, list[str]]] = field(default_factory=list)

    @override
    def run(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
        tty: bool = False,
        meter: Meter | None = None,
    ) -> int:
        command = [str(arg) for arg in args]
        if command[0] == "jj":
            return Shell.run(self, *args, cwd=cwd, env=env, check=check)
        self.ran.append((cwd or self.cwd, command))
        return 0


def test_a_new_lane_has_its_package_built_after_its_install(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.jj("bookmark", "set", "--quiet", "main", "-r", repo.commit("base"))
    env = {**repo.env, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget")}
    shell = Setup(repo.root, env, output=Output())
    path = tmp_path / "w-lane"

    Lane(Workspace(repo.root), shell, Output()).run("lane", path=path)

    lane = Workspace(path)
    install = shell.ran.index((path, ["pnpm", "install", "--offline"]))
    assert (lane.package, [lane.vp, "run", "build:ts"]) in shell.ran[install + 1 :]


def test_a_new_lane_records_its_base_in_a_bookmark_that_follows_rewrites(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    base = repo.commit("base")
    env = {**repo.env, "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget")}
    shell = Setup(repo.root, env, output=Output())

    Lane(Workspace(repo.root), shell, Output()).run("lane", base=base, path=tmp_path / "w-lane")
    repo.jj("describe", "--quiet", "-r", base, "-m", "rewritten")

    assert repo.field(Lane.bookmark("lane"), "change_id") == base
    assert repo.described(Lane.bookmark("lane")) == ["rewritten"]

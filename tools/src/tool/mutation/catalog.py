from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, ClassVar

from tool.mutation.mutant import Mutant

if TYPE_CHECKING:
    from tool.core.shell import Shell
    from tool.core.workspace import Workspace
    from tool.mutation.scope import Scope


@dataclass(frozen=True, slots=True)
class Catalog:
    """The mutants the rules under `.ast-grep/mutants/` make of a scope's files.

    Each rule is an ast-grep rule with a `fix`, kept apart from the shape rules the root
    `sgconfig.yml` scans; `.ast-grep/mutants.yml` names its directory. A match is a mutant only
    on a line the scope holds.
    """

    workspace: Workspace
    shell: Shell

    CONFIG: ClassVar[str] = ".ast-grep/mutants.yml"

    def list(self, scope: Scope) -> tuple[Mutant, ...]:
        if not scope.paths:
            return ()
        listed = self.shell.read(
            self.workspace.bin("ast-grep"),
            "scan",
            "--config",
            self.CONFIG,
            "--json=compact",
            *scope.paths,
            cwd=self.workspace.root,
        )
        mutants = []
        for match in json.loads(listed or "[]"):
            path = match.get("file", "") if isinstance(match, dict) else ""
            what = str(match.get("message") or match.get("ruleId")) if path else ""
            mutant = Mutant.decode(match, path, what)
            if mutant is not None and scope.holds(path, mutant.line):
                mutants.append(mutant)
        return tuple(sorted(mutants, key=lambda mutant: (mutant.path, mutant.start, mutant.what)))

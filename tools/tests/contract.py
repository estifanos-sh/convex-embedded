import json
from pathlib import Path
from typing import Any

from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
import pytest

from tool.contract import contract as module
from tool.contract.canonical import Canonical
from tool.contract.contract import Contract
from tool.contract.declaration import Declaration
from tool.core.shell import Shell
from tool.core.workspace import Workspace

COMPONENT = "packages/embedded/src/component/_generated/component.ts"
RUST = {"crates/binding/src/call.rs": "fn call() {}\n"}


class Emitted:
    """The binding's TypeScript as a fixed text: staging is judged here, not the emitter."""

    def __init__(self, _binding: object) -> None:
        pass

    def source(self) -> str:
        return "export const call = 1;\n"

    def testkit(self) -> str:
        return "export const testkit = 1;\n"

    def commands(self, _root: str) -> str:
        return "export const commands = 1;\n"


def declared(bounds: tuple[int, int, int]) -> Declaration:
    chunk, most, pages = bounds
    data: dict[str, Any] = {
        "surface": {"endpoints": {"page": "p", "pull": "l", "push": "s", "upload": "u"}},
        "checkpoint": {"chunkBytes": chunk, "maxBytes": most},
        "requests": {
            "pageRows": chunk,
            "pageBatch": most,
            "inboxPages": pages,
            "historyFields": 1,
            "reasonChars": 1,
        },
    }
    return Declaration(data)


bound = st.integers(min_value=1, max_value=2**31)
digest = st.text(alphabet="0123456789abcdef", min_size=64, max_size=64).map(
    lambda hexits: json.dumps(f"sha256:{hexits}"),
)


@settings(max_examples=40, suppress_health_check=[HealthCheck.function_scoped_fixture])
@given(
    before=st.tuples(bound, bound, bound),
    after=st.tuples(bound, bound, bound),
    ids=st.fixed_dictionaries(dict.fromkeys(Contract.NAMES, digest)),
)
def test_staging_applies_the_declaration_before_any_identity_is_derived(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    before: tuple[int, int, int],
    after: tuple[int, int, int],
    ids: dict[str, str],
) -> None:
    """Stage a checkout generated from one declaration with another.

    Every output then holds what the new declaration decides, an output it does not change keeps
    its identities, and staging again writes nothing.
    """
    root = tmp_path / "checkout"
    for path in (root / COMPONENT, root / "crates/binding/src/call.rs"):
        path.parent.mkdir(parents=True, exist_ok=True)
    (root / COMPONENT).write_text(f'contractId: "{Contract.PENDING}"\n')
    monkeypatch.setattr(module, "TypeScript", Emitted)
    monkeypatch.setattr(Declaration, "binding", property(lambda _: None))
    monkeypatch.setattr(Declaration, "plan", property(lambda _: None))
    monkeypatch.setattr(Declaration, "root", property(lambda _: "Commands"))
    monkeypatch.setattr(Contract, "format", staticmethod(lambda *_: RUST))
    monkeypatch.setattr(Shell, "run", lambda *_, **__: None)
    workspace = Workspace(root)
    shell = Shell(root)
    for path, content in Contract.render(declared(before), RUST, root, ids).items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
    held = {path: path.read_text() for path in root.rglob("*") if path.is_file()}

    monkeypatch.setattr(Declaration, "open", classmethod(lambda *_: declared(after)))
    staged = Contract.stage(workspace, shell)

    wanted = Contract.render(declared(after), RUST, root, ids)
    for path, content in wanted.items():
        assert Canonical.mask(path.read_text()) == Canonical.mask(content)
        if path not in staged:
            assert path.read_text() == held[path]
    assert (before == after) == (not staged)
    assert Contract.stage(workspace, shell) == []

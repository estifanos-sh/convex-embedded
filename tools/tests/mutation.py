from dataclasses import dataclass, field
import json
import os
from pathlib import Path
import shutil
from typing import override

import pytest

from tool.core.budget import Lease
from tool.core.dist import HELD as DIST
from tool.core.dist import Dist
from tool.core.error import FailureError, InvalidError
from tool.core.output import Output
from tool.core.shell import Shell
from tool.core.tally import Tally
from tool.core.tree import Tree
from tool.core.workspace import Workspace
from tool.mutation.catalog import Catalog
from tool.mutation.copy import Copy
from tool.mutation.coverage import Coverage
from tool.mutation.equivalents import Equivalence, Equivalents
from tool.mutation.judge import Judge, Stage
from tool.mutation.mutant import Mutant
from tool.mutation.scope import Scope
from tool.mutation.typescript import Typescript
from tool.suite.vitest import Vitest

SOURCE = "packages/embedded/src/lib/a.ts"
OTHER = "packages/embedded/src/lib/c.ts"
GENERATED = "packages/embedded/src/contract/generated.ts"
# Slots a run holds, each its own copy.
COPIES = 2
PATCH = f"""diff --git a/{SOURCE} b/{SOURCE}
--- a/{SOURCE}
+++ b/{SOURCE}
@@ -1,3 +1,4 @@
 const keep = 1;
-const gone = 2;
+const kept = 2;
+const added = a < b;
 const tail = 3;
diff --git a/packages/embedded/tests/unit/a.ts b/packages/embedded/tests/unit/a.ts
--- a/packages/embedded/tests/unit/a.ts
+++ b/packages/embedded/tests/unit/a.ts
@@ -1 +1 @@
-old
+new
diff --git a/{GENERATED} b/{GENERATED}
--- a/{GENERATED}
+++ b/{GENERATED}
@@ -1 +1 @@
-old
+new
"""


def test_a_patch_scopes_the_lines_it_adds_to_the_package_sources_alone() -> None:
    scope = Scope.changed(PATCH)
    assert scope.files == ((SOURCE, frozenset({2, 3})),)
    assert scope.holds(SOURCE, 3)
    assert not scope.holds(SOURCE, 1)
    assert not scope.holds("packages/embedded/tests/unit/a.ts", 1)


def test_a_whole_file_scope_is_every_line_of_a_source_and_nothing_generated() -> None:
    scope = Scope.whole(
        [
            SOURCE,
            "packages/embedded/src/a.d.ts",
            "packages/embedded/src/component/_generated/x.ts",
            "packages/embedded/src/storage/call.ts",
            "packages/embedded/src/storage/contract.ts",
        ],
    )
    assert scope.paths == (SOURCE,)
    assert scope.holds(SOURCE, 999)


def test_a_mutant_rewrites_its_bytes_and_is_named_as_cargo_mutants_names_one() -> None:
    match = {
        "replacement": "a <= b",
        "range": {
            "byteOffset": {"start": 4, "end": 9},
            "start": {"line": 2, "column": 4},
            "end": {"line": 2, "column": 9},
        },
    }
    mutant = Mutant.decode(match, SOURCE, "replace < with <=")
    assert mutant is not None
    assert mutant.apply(b"x = a < b;") == b"x = a <= b;"
    assert mutant.name == f"{SOURCE}:3:5-3:10: replace < with <="
    assert Mutant.decode({"range": match["range"]}, SOURCE, "") is None


def _checkout(tmp_path: Path, source: str) -> Workspace:
    """Make a checkout holding `source` as the package's one source, beside this one's rules."""
    real = Workspace.open().root
    (tmp_path / ".ast-grep").mkdir()
    for rules in ("mutants.yml", "mutants"):
        (tmp_path / ".ast-grep" / rules).symlink_to(real / ".ast-grep" / rules)
    (tmp_path / "node_modules").symlink_to(real / "node_modules")
    path = tmp_path / SOURCE
    path.parent.mkdir(parents=True)
    path.write_text(source)
    (tmp_path / "packages/embedded/node_modules").mkdir()
    (tmp_path / "packages/embedded/tests").mkdir()
    (tmp_path / "packages/embedded/tests/a.ts").write_text("test")
    return Workspace(tmp_path)


def test_the_rules_make_mutants_only_on_the_lines_in_scope(tmp_path: Path) -> None:
    workspace = _checkout(tmp_path, "const one = a < b;\nconst two = c < d;\n")
    catalog = Catalog(workspace, Shell(tmp_path))
    every = catalog.list(Scope.whole([SOURCE]))
    assert {mutant.line for mutant in every} == {1, 2}
    assert any(mutant.what == "replace < with <=" for mutant in every)
    second = catalog.list(Scope(((SOURCE, frozenset({2})),)))
    assert second
    assert {mutant.line for mutant in second} == {2}
    source = (tmp_path / SOURCE).read_bytes()
    for mutant in second:
        assert mutant.apply(source) != source


def test_nested_expressions_starting_at_one_column_name_distinct_mutants(tmp_path: Path) -> None:
    workspace = _checkout(tmp_path, "const all = a && b && c;\n")
    every = Catalog(workspace, Shell(tmp_path)).list(Scope.whole([SOURCE]))
    swaps = [mutant.until for mutant in every if mutant.what == "replace && with ||"]
    assert sorted(swaps) == [(1, 19), (1, 24)]
    assert len({mutant.name for mutant in every}) == len(every)


def _list(root: Path, entry: Equivalence, name: str | None = None) -> Path:
    """Write `entry` as its own file under the equivalents directory, by default its own name."""
    directory = root / Equivalents.PATH
    directory.mkdir(parents=True, exist_ok=True)
    match = "" if entry.match is None else f"match = {json.dumps(entry.match)}\n"
    path = directory / (name or entry.name)
    path.write_text(
        f"file = {json.dumps(entry.file)}\nrule = {json.dumps(entry.rule)}\n"
        f"line = {json.dumps(entry.line)}\n{match}reason = {json.dumps(entry.reason)}\n",
    )
    return path


def test_lanes_listing_equivalents_write_disjoint_files_read_back_as_one_set(
    tmp_path: Path,
) -> None:
    """Two lanes each listing mutants touch no file the other does, or the same file alike."""
    workspace = Workspace(tmp_path)
    ours = [Equivalence(SOURCE, "lt-le", f"line {index}", "ours") for index in range(3)]
    theirs = [Equivalence(SOURCE, "lt-le", f"line {index}", "theirs") for index in range(2, 5)]
    shared = Equivalence(OTHER, "ne-eq", "x", "both")
    written = [_list(tmp_path, entry) for entry in [*ours, shared]]
    paths = {entry.name for entry in [*theirs, shared]}
    assert {path.name for path in written} & paths == {shared.name, ours[2].name}
    for entry in theirs[1:]:
        _list(tmp_path, entry)
    assert {(e.line, e.reason) for e in Equivalents.open(workspace).entries} == {
        *((e.line, e.reason) for e in ours),
        ("line 3", "theirs"),
        ("line 4", "theirs"),
        ("x", "both"),
    }


def test_an_entry_in_a_file_its_identity_does_not_name_is_refused(tmp_path: Path) -> None:
    _list(tmp_path, Equivalence(SOURCE, "lt-le", "a", "r"), name="elsewhere.toml")
    with pytest.raises(InvalidError, match=r"elsewhere\.toml"):
        Equivalents.open(Workspace(tmp_path))


def test_a_listed_equivalent_is_named_by_its_line_text_wherever_the_line_moves(
    tmp_path: Path,
) -> None:
    workspace = _checkout(tmp_path, "const one = a < b;\nconst two = a < b && c < d;\n")
    _list(
        tmp_path,
        Equivalence(SOURCE, "lt-le", "const two = a < b && c < d;", "c is never d", "c < d"),
    )
    equivalents = Equivalents.open(workspace)
    catalog = Catalog(workspace, Shell(tmp_path))
    for prefix in ("", "// a line above moves it\n"):
        source = tmp_path / SOURCE
        source.write_text(prefix + source.read_text().removeprefix("// a line above moves it\n"))
        listed = [
            mutant
            for mutant in catalog.list(Scope.whole([SOURCE]))
            if equivalents.reason(mutant, source.read_bytes()) is not None
        ]
        assert [(mutant.rule, mutant.line - prefix.count("\n")) for mutant in listed] == [
            ("lt-le", 2),
        ]
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    every = catalog.list(Scope.whole([SOURCE]))
    named = typescript.equivalent(every)
    assert list(named.values()) == ["c is never d"]
    scoring = typescript.settle(tuple(m for m in every if m.name not in named), [], named)
    assert set(named) <= set(scoring.scored)
    assert not set(named) & set(scoring.missed)
    report = tmp_path / Typescript.REPORT
    assert (report / "equivalent.txt").read_text() == "".join(
        f"{name}: {reason}\n" for name, reason in named.items()
    )


def test_an_entry_naming_no_mutant_is_said(tmp_path: Path) -> None:
    workspace = _checkout(tmp_path, "const one = a < b;\n")
    _list(tmp_path, Equivalence(SOURCE, "lt-le", "gone", "r"))
    said = tmp_path / "said.log"
    typescript = Typescript(workspace, Shell(tmp_path, log=said), Output())
    every = Catalog(workspace, Shell(tmp_path)).list(Scope.whole([SOURCE]))
    assert typescript.equivalent(every) == {}
    assert "no lt-le mutant" in said.read_text()


def test_a_copy_rewrites_only_itself_and_links_what_it_never_mutates(tmp_path: Path) -> None:
    workspace = _checkout(tmp_path, "const one = a < b;\n")
    copy = Copy.open(workspace)
    try:
        assert copy.root.is_relative_to(workspace.outside)
        assert (copy.package / "node_modules").is_symlink()
        assert not (copy.package / "tests").is_symlink()
        mutant = Mutant(SOURCE, 1, 13, 12, 17, "a <= b", "replace < with <=")
        with copy.mutated(mutant) as path:
            assert path.read_text() == "const one = a <= b;\n"
            assert (tmp_path / SOURCE).read_text() == "const one = a < b;\n"
        assert (copy.root / SOURCE).read_text() == "const one = a < b;\n"
    finally:
        copy.close()
    assert not copy.root.exists()


@dataclass(frozen=True, slots=True)
class Scripted(Judge):
    """A judge that answers each mutant's scripted verdict per pass, and records each call."""

    verdicts: dict[tuple[str, int], str] = field(default_factory=dict)
    calls: list[tuple[str, tuple[str, ...], int]] = field(default_factory=list)

    @staticmethod
    def judged(selection: tuple[str, ...]) -> int:
        if selection[0] == "related":
            return 1
        return 0 if len(selection) > 1 else 2

    @override
    def judge(self, mutant: Mutant, stages: tuple[Stage, ...], report: Path) -> str:
        for stage in stages:
            judged = self.judged(stage.selection)
            self.calls.append((mutant.name, stage.lanes, judged))
            verdict = self.verdicts[mutant.name, judged]
            if verdict != "missed":
                return verdict
        return "missed"

    @override
    def typed(self) -> bool:
        return True

    @override
    def run(
        self,
        lanes: tuple[str, ...],
        report: Path,
        *,
        timeout: float,
        selection: tuple[str, ...] = ("run",),
    ) -> tuple[int | None, Tally | None]:
        return 0, Tally(executed=1)


def _mutant(line: int, path: str = SOURCE) -> Mutant:
    return Mutant(path, line, 1, 0, 1, "x", f"rule {line}")


# Lines 1 to 4 of SOURCE: 1 run by a.ts, 2 by a.ts and b.ts, 3 by b.ts, 4 by none; OTHER by none.
COVERAGE = Coverage(
    {
        "src/lib/a.ts": {
            1: ("tests/unit/a.ts",),
            2: ("tests/unit/a.ts", "tests/unit/b.ts"),
            3: ("tests/unit/b.ts",),
        },
    },
    {"tests/unit/a.ts": 1.0, "tests/unit/b.ts": 2.0},
)


def test_each_deep_pass_judges_only_what_the_one_before_missed(tmp_path: Path) -> None:
    workspace = Workspace(tmp_path)
    copy = Copy(tmp_path / "copy")
    mutants = (*(_mutant(line) for line in range(1, 5)), _mutant(1, OTHER))
    names = [mutant.name for mutant in mutants]
    script = {
        (names[0], 0): "caught",
        (names[1], 0): "missed",
        (names[1], 1): "caught",
        (names[2], 0): "missed",
        (names[2], 1): "missed",
        (names[2], 2): "missed",
        (names[3], 1): "unviable",
        (names[4], 1): "missed",
        (names[4], 2): "caught",
    }
    judges = [Scripted(workspace, Shell(tmp_path), copy, 1, script) for _ in range(2)]
    typescript = Typescript(workspace, Shell(tmp_path), Output(), deep=True)
    passes = typescript.judge(list(judges), mutants, COVERAGE)
    called = sorted({(name, judged) for judge in judges for name, _, judged in judge.calls})
    assert called == sorted((name, judged) for name, judged in script)
    # Line 2 is executed by a.ts and b.ts: a.ts, the faster, runs first and b.ts after it.
    first = [stage for judge in judges for name, stage, judged in judge.calls if name == names[1]]
    assert len(first) == len(("a.ts", "b.ts", "related"))
    # A mutant judged by named test files starts only the lanes holding them.
    for judge in judges:
        for _, lanes, judged in judge.calls:
            assert lanes == (("unit",) if judged == 0 else Vitest.NODE)
    scoring = typescript.settle(mutants, passes)
    assert scoring.missed == (names[2],)
    assert scoring.scored == tuple(names)
    report = tmp_path / Typescript.REPORT
    assert (report / "missed.txt").read_text() == f"{names[2]}\n"
    assert (report / "caught.txt").read_text().splitlines() == sorted([*names[:2], names[4]])
    assert (report / "unviable.txt").read_text() == f"{names[3]}\n"
    assert typescript.survivors() == (names[2],)


def test_by_default_the_tests_executing_a_line_judge_it_and_one_no_test_runs_is_missed(
    tmp_path: Path,
) -> None:
    workspace = Workspace(tmp_path)
    copy = Copy(tmp_path / "copy")
    mutants = (_mutant(1), _mutant(3), _mutant(4), _mutant(1, OTHER))
    names = [mutant.name for mutant in mutants]
    script = {(names[0], 0): "caught", (names[1], 0): "missed"}
    judge = Scripted(workspace, Shell(tmp_path), copy, 1, script)
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    passes = typescript.judge([judge], mutants, COVERAGE)
    assert sorted((name, judged) for name, _, judged in judge.calls) == sorted(script)
    assert len(passes) == 1
    assert typescript.settle(mutants, passes).missed == tuple(sorted(names[1:]))


def test_a_mutant_is_judged_by_exactly_the_tests_that_execute_its_span(tmp_path: Path) -> None:
    workspace = Workspace(tmp_path)
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    spanning = Mutant(SOURCE, 1, 1, 0, 1, "x", "span", until=(3, 1))
    assert typescript.ladder(_mutant(1), COVERAGE) == (("run", "tests/unit/a.ts"),)
    assert typescript.ladder(spanning, COVERAGE) == (("run", "tests/unit/a.ts", "tests/unit/b.ts"),)
    assert typescript.ladder(_mutant(4), COVERAGE) == ((),)
    deep = Typescript(workspace, Shell(tmp_path), Output(), deep=True)
    related = ("related", "src/lib/a.ts", "--run")
    assert deep.ladder(_mutant(2), COVERAGE) == (
        ("run", "tests/unit/a.ts", "tests/unit/b.ts"),
        related,
        ("run",),
    )
    assert COVERAGE.seconds(("tests/unit/a.ts", "tests/unit/b.ts")) == sum(
        COVERAGE.durations.values(),
    )
    assert Coverage.decode(COVERAGE.encode()) == COVERAGE


@dataclass(frozen=True, slots=True)
class Empty(Judge):
    """A judge whose every run passes having executed no test, as a selection matching none does."""

    @override
    def typed(self) -> bool:
        return True

    @override
    def run(
        self,
        lanes: tuple[str, ...],
        report: Path,
        *,
        timeout: float,
        selection: tuple[str, ...] = ("run",),
    ) -> tuple[int | None, Tally | None]:
        return 0, Tally()


def test_a_judging_run_that_executes_no_test_is_an_error_never_a_verdict(tmp_path: Path) -> None:
    copy = Copy(tmp_path / "copy")
    source = copy.root / SOURCE
    source.parent.mkdir(parents=True)
    source.write_text("const one = a < b;\n")
    judge = Empty(Workspace(tmp_path), Shell(tmp_path), copy, 1)
    with pytest.raises(FailureError, match="executed no test"):
        judge.judge(_mutant(1), (Stage(Vitest.NODE, ("run",), 1.0),), tmp_path / "report.json")
    assert source.read_text() == "const one = a < b;\n"


@dataclass(frozen=True, slots=True)
class Untyped(Scripted):
    """A judge whose copy `tsc` refuses before any mutant is written."""

    @override
    def typed(self) -> bool:
        return False


def test_a_package_tsc_refuses_unmutated_is_never_scored(tmp_path: Path) -> None:
    workspace = Workspace(tmp_path)
    judge = Untyped(workspace, Shell(tmp_path), Copy(tmp_path / "copy"), 1)
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    with pytest.raises(FailureError, match="unmutated"):
        typescript.judge([judge], (_mutant(1),), None)
    assert judge.calls == []


def test_named_tests_alone_judge_in_one_pass(tmp_path: Path) -> None:
    workspace = Workspace(tmp_path)
    copy = Copy(tmp_path / "copy")
    mutants = (_mutant(1), _mutant(2))
    names = [mutant.name for mutant in mutants]
    named = ("tests/unit/recovery.ts",)
    script = {(names[0], 0): "caught", (names[1], 0): "missed"}
    judge = Scripted(workspace, Shell(tmp_path), copy, 1, script)
    typescript = Typescript(workspace, Shell(tmp_path), Output(), named)
    assert typescript.ladder(_mutant(1), None) == (("run", *named),)
    passes = typescript.judge([judge], mutants, None)
    assert [name for name, _, _ in judge.calls] == names
    assert typescript.settle(mutants, passes).missed == (names[1],)


@dataclass(frozen=True, slots=True)
class Held(Typescript):
    """A run that records what the judges' shell holds instead of judging."""

    seen: list[tuple[dict[str, str], int]] = field(default_factory=list)

    @override
    def build(self, lanes: set[str]) -> None:
        assert Tree.HELD not in self.shell.env

    @override
    def coverage(self, lanes: set[str]) -> Coverage | None:
        return None

    @override
    def judge(
        self,
        judges: list[Judge],
        mutants: tuple[Mutant, ...],
        coverage: Coverage | None,
    ) -> list[dict[str, list[str]]]:
        self.seen.append((dict(judges[0].shell.env), len(judges)))
        assert all(judge.copy.root.is_dir() for judge in judges)
        return [
            {
                "caught": [mutant.name for mutant in mutants],
                "missed": [],
                "timeout": [],
                "unviable": [],
            },
        ]


def test_the_copies_are_made_under_the_tree_and_judged_under_dist_and_budget_slots(
    tmp_path: Path,
) -> None:
    workspace = _checkout(tmp_path, "const one = a < b;\nconst two = c < d;\n")
    env = {
        **os.environ,
        "CONVEX_EMBEDDED_BUDGET_DIR": str(tmp_path / "budget"),
        "CONVEX_EMBEDDED_BUDGET_SLOTS": "4",
        "CONVEX_EMBEDDED_BUDGET_CORES": "2",
    }
    for name in ("CONVEX_EMBEDDED_BUDGET_LEASE", "MAKEFLAGS", Tree.HELD, DIST):
        env.pop(name, None)
    held = Held(workspace, Shell(tmp_path, env), Output())
    scoring = held.score(Scope.whole([SOURCE]), jobs=COPIES)
    assert scoring is not None
    assert not scoring.missed
    [(seen, copies)] = held.seen
    assert copies == COPIES
    assert seen[Tree.HELD] == f"read:{Tree.open(workspace).path}"
    assert seen[DIST] == f"read:{Dist.open(workspace).path}"
    lease = Lease.decode(seen)
    assert lease is not None
    assert lease.cores == COPIES * 2
    assert not list(workspace.outside.glob("mutants-*"))


def test_a_mutant_s_executing_files_run_fastest_first_in_doubling_runs(tmp_path: Path) -> None:
    workspace = Workspace(tmp_path)
    files = {f"tests/unit/t{index}.ts": float(7 - index) for index in range(7)}
    coverage = Coverage({"src/lib/a.ts": {1: tuple(files)}}, files)
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    judge = Scripted(workspace, Shell(tmp_path), Copy(tmp_path / "copy"), 1)
    mutant = _mutant(1)
    [ladder] = typescript.ladder(mutant, coverage)
    stages = typescript.stages(judge, [mutant], {mutant.name: ladder}, coverage)[mutant.name]
    fastest = sorted(files, key=files.__getitem__)
    assert [stage.selection[1:] for stage in stages] == [
        tuple(fastest[:1]),
        tuple(fastest[1:3]),
        tuple(fastest[3:7]),
    ]
    assert all(stage.lanes == ("unit",) for stage in stages)
    assert [stage.timeout for stage in stages] == [
        Typescript.PATIENCE * coverage.seconds(stage.selection[1:]) + Typescript.MARGIN
        for stage in stages
    ]


def test_each_run_starts_the_lanes_its_executing_files_are_in_whatever_the_source_s_own(
    tmp_path: Path,
) -> None:
    """A component source's own lane is the server's, yet laws in other lanes execute its lines."""
    workspace = Workspace(tmp_path)
    path = "packages/embedded/src/component/materialize.ts"
    files = {
        "tests/unit/fields.ts": 1.0,
        "tests/storage/native.ts": 2.0,
        "tests/runtime/refusal.ts": 3.0,
        "tests/server/page.ts": 4.0,
        "tests/server/log.ts": 5.0,
    }
    coverage = Coverage({"src/component/materialize.ts": {1: tuple(files)}}, files)
    typescript = Typescript(workspace, Shell(tmp_path), Output())
    judge = Scripted(workspace, Shell(tmp_path), Copy(tmp_path / "copy"), 1)
    mutant = _mutant(1, path)
    assert typescript.lanes(path) == ("server",)
    [ladder] = typescript.ladder(mutant, coverage)
    stages = typescript.stages(judge, [mutant], {mutant.name: ladder}, coverage)[mutant.name]
    for stage in stages:
        held = {file.split("/")[1] for file in stage.selection[1:]}
        assert set(stage.lanes) == held, stage


def test_lanes_prepared_at_once_each_drop_the_old_tree_s_coverage_without_failing(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """Another lane of a validate may drop an old entry between this one listing and dropping it."""
    workspace = Workspace(tmp_path)
    store = workspace.scratch / Coverage.STORE
    (store / "old" / "unit").mkdir(parents=True)
    (store / "old-unit.json").write_text("{}")
    listed = list(store.glob("*"))
    shutil.rmtree(store / "old")
    (store / "old-unit.json").unlink()
    monkeypatch.setattr(Path, "glob", lambda _self, _pattern: iter(listed))
    directory = Coverage.lane(workspace, "new", "unit")
    assert directory == store / "new" / "unit"
    assert directory.is_dir()


def test_a_mutant_s_map_holds_every_lane_mapped_under_the_tree_not_only_its_file_s(
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A server source's line is executed by a unit law a validate's unit lane mapped."""
    workspace = Workspace(tmp_path)
    monkeypatch.setattr(Coverage, "key", classmethod(lambda _cls, *_: "k"))
    store = workspace.scratch / Coverage.STORE / "k"
    for lane, test in (("unit", "tests/unit/restore.ts"), ("server", "tests/server/page.ts")):
        (store / lane).mkdir(parents=True)
        (store / lane / Coverage.TIMES).write_text(json.dumps({test: 1.0}))
        (store / lane / "t.json").write_text(
            json.dumps({"test": test, "covered": {"src/component/revision.ts": [204]}}),
        )

    def ran(*_: object, **__: object) -> None:
        pytest.fail("a lane already mapped under the key ran again")

    monkeypatch.setattr(Vitest, "run", ran)
    mapped = Coverage.open(workspace, Shell(tmp_path), ["server"])
    assert mapped.lines["src/component/revision.ts"][204] == (
        "tests/server/page.ts",
        "tests/unit/restore.ts",
    )

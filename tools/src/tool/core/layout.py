from dataclasses import dataclass
from pathlib import PurePosixPath
import re
from typing import TYPE_CHECKING, ClassVar, Self

if TYPE_CHECKING:
    from tool.core.shell import Shell


@dataclass(frozen=True)
class Layout:
    """Where tests live and what they are called (AGENTS.md, Shape).

    Tests live in a crate's `tests/`, never in `src/`; every test path is one lowercase word per
    folder and file, named for its domain, never for the tool that runs it.
    """

    # Tracked paths only: ignored output such as vitest's `__screenshots__` is not a test.
    files: tuple[str, ...]

    WORD: ClassVar[re.Pattern[str]] = re.compile(r"^[a-z0-9]+$")
    TOOLS: ClassVar[tuple[str, ...]] = (
        "hegel",
        "vitest",
        "playwright",
        "proptest",
        "nextest",
        "insta",
        "fastcheck",
    )
    # Test paths that break the naming rule and have not moved yet. Remove an entry when its file
    # moves; the check fails on any listed path that no longer breaks the rule.
    PENDING: ClassVar[frozenset[str]] = frozenset(
        {
            "packages/embedded/tests/bench/fold-cost.ts",
            "packages/embedded/tests/bench/wal-fence.ts",
            "packages/embedded/tests/browser/durability-worker.ts",
            "packages/embedded/tests/browser/field-author.ts",
            "packages/embedded/tests/browser/harness/paged-probe.ts",
            "packages/embedded/tests/browser/harness/paged-workers.ts",
            "packages/embedded/tests/browser/paged-field-worker.ts",
            "packages/embedded/tests/browser/paged-field.ts",
            "packages/embedded/tests/browser/paged-worker.ts",
            "packages/embedded/tests/config/bench-options.ts",
            "packages/embedded/tests/config/paged-field.ts",
            "packages/embedded/tests/remote/editor-concurrency.ts",
            "packages/embedded/tests/server/fold-cost.ts",
            "packages/embedded/tests/server/hosted-cost.ts",
            "packages/embedded/tests/server/requirement-slots.ts",
            "packages/embedded/tests/storage/author-refused.ts",
            "packages/embedded/tests/storage/hegel-closure.ts",
            "packages/embedded/tests/storage/hegel-derivation.ts",
            "packages/embedded/tests/storage/hegel-parity.ts",
            "packages/embedded/tests/storage/native-journal.ts",
            "packages/embedded/tests/surface/browser-runtime-imports.ts",
            "packages/embedded/tests/testkit/browser/hostedPage.ts",
            "packages/embedded/tests/unit/devtools-handle.ts",
            "packages/embedded/tests/unit/devtools-json.ts",
            "packages/embedded/tests/unit/devtools-panel.ts",
            "packages/embedded/tests/unit/devtools-spans.ts",
            "packages/embedded/tests/unit/field-backend.ts",
            "packages/embedded/tests/unit/merge/admission-cost.ts",
            "packages/embedded/tests/unit/merge/admission-depth.ts",
            "packages/embedded/tests/unit/merge/author-plan.ts",
            "packages/embedded/tests/unit/merge/clock-hashes.ts",
            "packages/embedded/tests/unit/merge/requirement-combined.ts",
            "packages/embedded/tests/unit/merge/requirement-range.ts",
            "packages/embedded/tests/unit/merge/requirement-set.ts",
            "packages/embedded/tests/unit/merge/requirement-tree.ts",
            "packages/embedded/tests/unit/merge/restore-authority.ts",
            "packages/embedded/tests/unit/push-envelope.ts",
            "packages/embedded/tests/unit/query-cursor.ts",
            "packages/embedded/tests/unit/storage-binding-parity.ts",
            "packages/embedded/tests/unit/wasm-artifact.ts",
            "packages/embedded/tests/unit/worker-status.ts",
        },
    )
    pending: frozenset[str] = PENDING

    @classmethod
    def open(cls, shell: Shell) -> Self:
        return cls(tuple(shell.read("jj", "file", "list").splitlines()))

    def check(self) -> list[str]:
        """Return every layout violation, one line each."""
        found = [f"{path}: a test file under src/" for path in self.sources()]
        broken = {path for path in self.tests() if self.misnamed(path)}
        found += [
            f"{path}: not one word per folder and file" for path in sorted(broken - self.pending)
        ]
        found += [
            f"{path}: listed as pending but no longer breaks the rule; drop it from Layout.PENDING"
            for path in sorted(self.pending - broken)
        ]
        return found

    def sources(self) -> list[str]:
        return sorted(
            path
            for path in self.files
            if PurePosixPath(path).full_match("crates/*/src/**/*.rs")
            and (path.endswith(("/tests.rs", "_tests.rs")))
        )

    def tests(self) -> list[str]:
        return sorted(
            path
            for path in self.files
            if PurePosixPath(path).full_match("crates/*/tests/**/*.rs")
            or (
                PurePosixPath(path).full_match("packages/embedded/tests/**/*")
                and path.endswith((".ts", ".tsx", ".mts"))
                and not self.generated(PurePosixPath(path))
            )
        )

    def misnamed(self, path: str) -> bool:
        """Whether a folder or file below `tests/` is not one word, or names a tool."""
        parts = path.split("/")
        below = parts[parts.index("tests") + 1 :]
        # A role suffix such as `.setup` or `.bench` is not part of the name.
        names = [*below[:-1], below[-1].split(".")[0]]
        return any(
            not self.WORD.match(name) or any(tool in name for tool in self.TOOLS) for name in names
        )

    def generated(self, path: PurePosixPath) -> bool:
        return (
            "_generated" in path.parts
            or path.name.endswith((".d.ts", ".generated.ts"))
            or "node_modules" in path.parts
        )

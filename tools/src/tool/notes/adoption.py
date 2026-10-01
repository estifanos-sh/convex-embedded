import re
from typing import TYPE_CHECKING, ClassVar

from tool.notes.candidate import Candidate, Reason
from tool.notes.mention import Mention
from tool.pnpm.settings import Settings

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.notes.entry import Entry


class Adoption:
    """Where the moved releases may simplify our code, found by searching our own source.

    Three searches, one `rg` each: identifiers a new feature's notes name in code spans, matched
    as whole words in our source; our comments that name a moved package beside a marker of a
    workaround; and every override, patch and exact pin we hold.
    """

    ROOTS: ClassVar[tuple[str, ...]] = ("packages", "crates", "demos", "tools")
    CONFIGS: ClassVar[tuple[str, ...]] = ("pnpm-workspace.yaml", "Cargo.toml", "package.json")
    SKIP: ClassVar[tuple[str, ...]] = (
        "!**/_generated/**", "!**/generated.ts", "!*.snap", "!*.lock", "!**/CHANGELOG*",
        "!**/*.patch", "!tools/tests/**",
    )  # fmt: skip
    MARKER: ClassVar[str] = (
        r"(?i)\b(todo|fixme|hack|xxx|workaround|work around|until|upstream|once .* (fix|land))\b"
    )
    SPAN: ClassVar[re.Pattern[str]] = re.compile(r"`([^`\s]{4,80})`")
    IDENTIFIER: ClassVar[re.Pattern[str]] = re.compile(
        r"^(?:[A-Za-z_$][\w$]*(?:\.|::))*([A-Za-z_$][\w$]*)(\(\))?$",
    )
    # Letters an identifier needs before it says which API it means.
    SHORTEST: ClassVar[int] = 4
    # Names every codebase writes, which say nothing about which API a note means.
    COMMON: ClassVar[frozenset[str]] = frozenset({
        "Clone", "Copy", "Debug", "Default", "Display", "Send", "Sync", "Iterator", "String",
        "Option", "Result", "Error", "HashMap", "HashSet", "BTreeMap", "BTreeSet", "Promise",
        "Array", "Object", "Date", "JSON", "Self", "None", "Some", "Hash", "From", "Into",
        "Uint8Array", "Buffer", "Record", "Partial", "Readonly", "Symbol", "BigInt", "Number",
        "Boolean", "Function", "toString", "length", "TypeError", "Response", "Request",
    })  # fmt: skip
    # Places one identifier lists; candidates the report lists for one reason.
    PLACES: ClassVar[int] = 3
    LISTED: ClassVar[int] = 40
    PIN: ClassVar[re.Pattern[str]] = re.compile(r'^\s*([\w-]+)\s*=.*"=\s*[\d.]+')

    def __init__(self, root: Path, shell: Shell) -> None:
        self.root = root
        self.shell = shell

    def candidates(self, entries: tuple[Entry, ...]) -> tuple[Candidate, ...]:
        if not entries:
            return ()
        mention = Mention(entries)
        return (
            *self.features(entries)[: self.LISTED],
            *self.workarounds(mention)[: self.LISTED],
            *self.held(mention),
        )

    def search(self, *args: str, paths: tuple[str, ...]) -> list[tuple[str, str]]:
        """Return each `path:line` and its text `rg` finds under `paths` that exist."""
        present = [path for path in paths if (self.root / path).exists()]
        if not present:
            return []
        skip = [word for glob in self.SKIP for word in ("--glob", glob)]
        found = self.shell.capture(
            "rg", "--line-number", "--no-heading", "--max-columns", "300", *skip, *args, *present,
            cwd=self.root,
        )  # fmt: skip
        hits = []
        for line in found.stdout.splitlines():
            path, number, text = [*line.split(":", 2), "", ""][:3]
            if number.isdigit():
                hits.append((f"{path}:{number}", text.strip()))
        return hits

    @classmethod
    def identifiers(cls, text: str) -> set[str]:
        """Return the API names a note's code spans write: called, qualified, or not one word."""
        found = set()
        for span in cls.SPAN.findall(text):
            name = cls.IDENTIFIER.match(span)
            if name is None or len(name[1]) < cls.SHORTEST:
                continue
            if name[1] in cls.COMMON:
                continue
            if name[2] or "." in span or "::" in span or not name[1].islower():
                found.add(name[1])
        return found

    def features(self, entries: tuple[Entry, ...]) -> list[Candidate]:
        wanted = {
            (entry.bump.name, line): self.identifiers(line.text)
            for entry in entries
            for line in entry.features
        }
        names = sorted(set().union(*wanted.values())) if wanted else []
        if not names:
            return []
        args = [
            "--fixed-strings",
            "--word-regexp",
            *(word for name in names for word in ("-e", name)),
        ]
        hits = self.search(*args, paths=self.ROOTS)
        candidates = []
        for (package, line), spans in wanted.items():
            matched = {
                (place, span)
                for place, text in hits
                for span in spans
                if re.search(rf"(?<![\w$]){re.escape(span)}(?![\w$])", text)
            }
            places = sorted({place for place, _ in matched})
            if places:
                link = line.link or ""
                named = ", ".join(f"`{span}`" for span in sorted({span for _, span in matched}))
                text = f"{line.text} ({line.version}; ours: {named})"
                candidates.append(
                    Candidate(Reason.FEATURE, (package,), text, link, tuple(places[: self.PLACES])),
                )
        return sorted(candidates)

    def workarounds(self, mention: Mention) -> list[Candidate]:
        hits = self.search("--regexp", self.MARKER, paths=(*self.ROOTS, *self.CONFIGS))
        return sorted(
            Candidate(Reason.WORKAROUND, named, text, places=(place,))
            for place, text in hits
            if (named := mention.named(text))
        )

    def held(self, mention: Mention) -> list[Candidate]:
        """Every override, patch and exact pin, with the comment above it and what it names."""
        found = []
        workspace = self.root / Settings.NAME
        lines = workspace.read_text().split("\n") if workspace.exists() else []
        for section in ("overrides", "patchedDependencies"):
            for key, (index, value) in Settings(workspace, lines).entries(section).items():
                if value == "catalog:":
                    continue
                note = self.comment(lines, index)
                text = f"{section} {key}: {value}" + (f" — {note}" if note else "")
                place = f"{Settings.NAME}:{index + 1}"
                found.append(Candidate(Reason.HELD, mention.named(text), text, places=(place,)))
        cargo = self.root / "Cargo.toml"
        for index, line in enumerate(cargo.read_text().split("\n") if cargo.exists() else ()):
            if self.PIN.match(line):
                text = line.strip()
                found.append(
                    Candidate(
                        Reason.HELD,
                        mention.named(text),
                        text,
                        places=(f"Cargo.toml:{index + 1}",),
                    ),
                )
        return sorted(found)

    @staticmethod
    def comment(lines: list[str], index: int) -> str:
        """Return the comment above line `index`, past the entries of its block, joined."""
        while index > 0 and lines[index - 1].startswith("  ") and "#" not in lines[index - 1][:4]:
            index -= 1
        above: list[str] = []
        while index > 0 and lines[index - 1].strip().startswith("#"):
            index -= 1
            above.insert(0, lines[index].strip().lstrip("#").strip())
        return " ".join(above)

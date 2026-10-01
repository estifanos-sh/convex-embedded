from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.notes.candidate import Reason
from tool.notes.scope import Scope

if TYPE_CHECKING:
    from pathlib import Path

    from tool.notes.candidate import Candidate
    from tool.notes.entry import Entry
    from tool.notes.line import Line


@dataclass(frozen=True, slots=True)
class Report:
    """The release notes of one update, written as `changelog.md` and `changelog.json`.

    Entries are grouped by scope in `Scope`'s order and listed by name within one; candidates by
    reason, then by what they name. The same moves and notes always write the same bytes,
    whatever order they were collected in.
    """

    # What the moves were measured against, such as "the update just run".
    against: str
    entries: tuple[Entry, ...]
    candidates: tuple[Candidate, ...] = ()

    MARKDOWN: ClassVar[str] = "changelog.md"
    JSON: ClassVar[str] = "changelog.json"
    HEADINGS: ClassVar[dict[Reason, tuple[str, str]]] = {
        Reason.FEATURE: (
            "New features naming our code",
            "Each names an identifier our source uses; adopt it where it removes code of ours.",
        ),
        Reason.WORKAROUND: (
            "Workarounds a release may fix",
            "Our comments that name a moved package beside a TODO, workaround or until.",
        ),
        Reason.HELD: (
            "Overrides, patches and pins",
            "Each holds something back; recheck whether the moved releases still need it.",
        ),
    }

    @property
    def ordered(self) -> tuple[Entry, ...]:
        return tuple(sorted(self.entries, key=lambda entry: entry.bump.sort))

    @property
    def counts(self) -> tuple[int, int, int]:
        """Return the breaking, feature and fix lines across every entry."""
        return (
            sum(len(entry.breaking) for entry in self.entries),
            sum(len(entry.features) for entry in self.entries),
            sum(len(entry.fixes) for entry in self.entries),
        )

    @property
    def summary(self) -> str:
        breaking, features, fixes = self.counts
        moved = len(self.entries)
        return (
            f"{moved} {'package' if moved == 1 else 'packages'} moved: {breaking} breaking, "
            f"{features} features, {fixes} fixes; {len(self.candidates)} adoption candidates"
        )

    def write(self, folder: Path) -> Path:
        folder.mkdir(parents=True, exist_ok=True)
        (folder / self.JSON).write_text(json.dumps(self.encode(), indent=2) + "\n")
        path = folder / self.MARKDOWN
        path.write_text(self.markdown())
        return path

    def encode(self) -> dict[str, Any]:
        return {
            "against": self.against,
            "scopes": {
                scope.value: [e.encode() for e in self.ordered if e.bump.scope is scope]
                for scope in Scope
            },
            "candidates": [candidate.encode() for candidate in sorted(self.candidates)],
        }

    def markdown(self) -> str:
        out = ["# Release notes", "", f"What moved against {self.against}: {self.summary}.", ""]
        for scope in Scope:
            entries = [entry for entry in self.ordered if entry.bump.scope is scope]
            if entries:
                out += [f"## {scope.value}", ""]
                for entry in entries:
                    out += self.entry(entry)
        out += self.adoption()
        return "\n".join(out).rstrip("\n") + "\n"

    def entry(self, entry: Entry) -> list[str]:
        bump = entry.bump
        links = " · ".join(f"<{link}>" for link in entry.links)
        source = entry.source or "no release notes found"
        out = [f"### {bump.name} {bump.old} → {bump.new}", "", f"{source} · {links}", ""]
        for title, lines in entry.parts:
            if lines:
                out += [f"**{title}**", "", *self.lines(lines, entry), ""]
        return out

    @staticmethod
    def lines(lines: tuple[Line, ...], entry: Entry) -> list[str]:
        links = {release.version: release.link for release in entry.releases}
        out = []
        for line in lines[: entry.SHOWN]:
            link = line.link or links.get(line.version, "")
            where = f"[{line.version}]({link})" if link else line.version
            out.append(f"- {line.text}" + (f" ({where})" if where else ""))
        if len(lines) > entry.SHOWN:
            more = f"{len(lines) - entry.SHOWN} more"
            out.append(f"- … {more} in <{entry.links[-1]}>" if entry.links else f"- … {more}")
        return out

    def adoption(self) -> list[str]:
        out = ["## Adoption candidates", ""]
        if not self.candidates:
            return [*out, "None found.", ""]
        for reason, (title, note) in self.HEADINGS.items():
            chosen = sorted(c for c in self.candidates if c.reason is reason)
            if not chosen:
                continue
            out += [f"### {title}", "", note, ""]
            for candidate in chosen:
                names = ", ".join(f"`{name}`" for name in candidate.names)
                places = ", ".join(f"`{place}`" for place in candidate.places)
                link = f" <{candidate.link}>" if candidate.link else ""
                lead = f"{names}: " if names else ""
                out.append(f"- {lead}{candidate.text}{link} — {places}")
            out.append("")
        return out

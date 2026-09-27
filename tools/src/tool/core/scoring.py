from dataclasses import asdict, dataclass
import json


@dataclass(frozen=True, slots=True)
class Scoring:
    """One mutants run: the mutants it scored and those every pass missed.

    `validate --changed` records beside them the fingerprint of the non-test Rust sources and
    diff it scored (`source`) and the digest of the whole diff (`diff`).
    """

    scored: tuple[str, ...]
    missed: tuple[str, ...]
    source: str = ""
    diff: str = ""

    @classmethod
    def decode(cls, text: str) -> Scoring | None:
        try:
            stored = json.loads(text)
        except ValueError:
            return None
        if not isinstance(stored, dict):
            return None
        scored, missed = stored.get("scored"), stored.get("missed")
        source, diff = stored.get("source"), stored.get("diff")
        lists = isinstance(scored, list) and isinstance(missed, list)
        if not lists or not isinstance(source, str) or not isinstance(diff, str):
            return None
        if not all(isinstance(name, str) for name in [*scored, *missed]):
            return None
        return cls(tuple(scored), tuple(missed), source, diff)

    def encode(self) -> str:
        return json.dumps(asdict(self), indent=1) + "\n"

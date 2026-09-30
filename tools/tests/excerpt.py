from hypothesis import given
from hypothesis import strategies as st

from tool.core.excerpt import Excerpt
from tool.theme.glyph import Glyph

PACKAGE = st.from_regex(r"@?[a-z][a-z0-9-]{0,12}(/[a-z][a-z0-9-]{0,8})?", fullmatch=True)
WARNING = PACKAGE.map(
    lambda name: f"[WARN] Skip adding {name} to the default catalog because it already exists",
)
NOISE = st.from_regex(r"[a-z]{1,8}( [a-z0-9]{1,8}){0,9}", fullmatch=True)
ERROR = st.from_regex(r"(ERR_[A-Z]{1,8}|error: [a-z]{1,8}|✕ [a-z]{1,8})", fullmatch=True)
LOG = st.lists(st.one_of(WARNING, NOISE, st.just(""), ERROR), max_size=300)


@given(LOG)
def test_the_first_error_line_leads_and_the_height_is_bounded(lines: list[str]) -> None:
    excerpt = Excerpt.fold(lines, reason="exited 1")

    errors = [line for line in lines if Excerpt.error(line)]
    first = errors[0] if errors else "exited 1"
    repeats = errors.count(first)
    assert excerpt.lines[0] == (first if repeats <= 1 else f"{Glyph.TIMES}{repeats} {first}")
    assert len(excerpt.lines) <= Excerpt.ERRORS + 1 + Excerpt.TAIL
    assert 0 <= excerpt.hidden <= sum(1 for line in lines if line.strip())


@given(st.lists(PACKAGE, min_size=2, max_size=60, unique=True))
def test_one_warning_about_many_packages_is_one_counted_line(names: list[str]) -> None:
    lines = [
        f"[WARN] Skip adding {name} to the default catalog because it already exists"
        for name in names
    ]
    excerpt = Excerpt.fold(lines)

    folded = f"{Glyph.TIMES}{len(names)} [WARN] Skip adding … to the default catalog"
    assert excerpt.lines == (f"{folded} because it already exists",)
    assert excerpt.hidden == 0

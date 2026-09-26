from tool.core.tally import Tally
from tool.suite.vitest import Vitest


def test_a_lane_whose_runner_failed_with_no_failing_test_does_not_pass() -> None:
    outcome = Vitest.evidenced("server", Tally(executed=139, errors=1))

    assert outcome.problems


def test_a_clean_run_passes() -> None:
    assert not Vitest.evidenced("server", Tally(executed=149)).problems

from tool.core.tally import Tally
from tool.suite.vitest import Vitest


def test_a_lane_whose_runner_failed_with_no_failing_test_does_not_pass() -> None:
    outcome = Vitest.evidenced("server", Tally(executed=139, errors=1))

    assert outcome.problems


def test_a_clean_run_passes() -> None:
    assert not Vitest.evidenced("server", Tally(executed=149)).problems


def test_a_change_to_the_shared_demo_app_runs_the_demo_unit_lane() -> None:
    for path in ("demos/app/lib/title.ts", "demos/app/convex/documents.ts"):
        assert "demo-unit" in Vitest.affected([path])


def test_no_change_selects_a_hosted_browser_or_counted_lane() -> None:
    for path in (
        "packages/embedded/src/component/merge/order.ts",
        "packages/embedded/src/runtime/client.ts",
        "packages/embedded/tests/server/plateau.ts",
        "packages/embedded/tests/browser/durability.ts",
        "crates/storage/src/store/core.rs",
        "pnpm-lock.yaml",
    ):
        assert set(Vitest.affected([path])) <= set(Vitest.ORDER)

import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Backoff } from "../../src/lib/backoff";
import { settings } from "../testkit/merge/history";

/**
 * Law: every retry in the package waits by one policy: the base doubled for each attempt before
 * it, never past the cap, and never shorter than the wait before it.
 */
test("a retry waits the base doubled per earlier attempt, capped, never less than before", () => {
  hegel.test((tc) => {
    const base = tc.draw(gs.integers({ minValue: 1, maxValue: 10_000 }));
    const cap = tc.draw(gs.integers({ minValue: base, maxValue: 120_000 }));
    const attempt = tc.draw(gs.integers({ minValue: 0, maxValue: 200 }));
    const backoff = new Backoff(base, cap);
    expect(backoff.wait(attempt)).toBe(Math.min(cap, base * 2 ** Math.min(attempt, 30)));
    expect(backoff.wait(0)).toBe(base);
    expect(backoff.wait(attempt + 1)).toBeGreaterThanOrEqual(backoff.wait(attempt));
    expect(backoff.wait(attempt)).toBeLessThanOrEqual(cap);
  }, settings(200));
});

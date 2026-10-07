import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { identityKey, IdentityError } from "../../src/merge/identity";
import { settings } from "../testkit/merge/history";

/**
 * A token identifier of any length derives its key, each part framed by its length so no text
 * can stand for another; one holding a lone surrogate, which no engine's text can carry, is
 * refused as `invalidLength`.
 */
test("an identity derives from text of any length and refuses a lone surrogate", async () => {
  await hegel.testAsync(async (tc) => {
    const text = tc.draw(gs.text({ maxSize: 2_000 }));
    const other = tc.draw(gs.text({ maxSize: 2_000 }));
    const [key, again, theirs] = await Promise.all([
      identityKey(text),
      identityKey(text),
      identityKey(other),
    ]);
    expect(key).toBe(again);
    if (other !== text) expect(theirs).not.toBe(key);
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: text.length }));
    const broken = `${text.slice(0, at)}\ud800${text.slice(at)}`;
    await expect(identityKey(broken)).rejects.toMatchObject({ code: "invalidLength" });
    await expect(identityKey(broken)).rejects.toBeInstanceOf(IdentityError);
  }, settings(100));
});

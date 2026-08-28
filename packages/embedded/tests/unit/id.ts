/**
 * Pins the fixture constructors and the id matchers to the production grammar.
 *
 * @remarks
 * These are the only tests whose subject is the test infrastructure itself, and they earn that
 * because the infrastructure was wrong: fixtures that minted ids failing `isLocalIdShape` made four
 * tests assert hosted ids as the expected result, and the discriminator they were written to cover
 * never ran. If a matcher and `createId` ever disagree, everything downstream of them is decorative.
 */
import { describe, expect, test } from "vite-plus/test";

import { isLocalIdForTable, isLocalIdShape } from "../../src/runtime/doc";
import { createId, hostedId, localIdForIndex, localIdForKey } from "../testkit/id";

describe("id fixtures", () => {
  test("the production constructor satisfies the local matcher", () => {
    const id = createId("messages");
    expect(id).toBeLocalId();
    expect(id).toBeLocalId("messages");
    expect(id).not.toBeLocalId("documents");
    expect(id).not.toBeHostedId();
  });

  test("stable local ids agree with the production predicate", () => {
    for (const id of [localIdForIndex("messages", 0), localIdForIndex("messages", 4_095)]) {
      expect(isLocalIdForTable("messages", id)).toBe(true);
      expect(id).toBeLocalId("messages");
    }
    expect(localIdForKey("documents", "second")).toBeLocalId("documents");
  });

  test("a hosted id can never read as local", () => {
    const id = hostedId();
    expect(isLocalIdShape(id)).toBe(false);
    expect(id).toBeHostedId();
    expect(id).not.toBeLocalId();
  });

  test("every hosted fixture id satisfies Convex's own grammar", () => {
    // The constructor's counter reaches the alphabet's letters, and a base36 rendering of it emits
    // `i`, `l`, `o`, and `u`, none of which a Convex id carries.
    for (let index = 0; index < 64; index += 1) expect(hostedId()).toBeHostedId();
  });

  test("the hosted matcher rejects what merely fails to look local", () => {
    // Each of these passed a matcher that only asked whether an id was not local, which is how a
    // corrupted id could stand in for a real one.
    expect("").not.toBeHostedId();
    expect("undefined").not.toBeHostedId();
    expect("null").not.toBeHostedId();
    expect("documents|zzzz").not.toBeHostedId();
    expect(localIdForIndex("documents", 7).replace("|", "")).not.toBeHostedId();
    // Convex's base32 alphabet carries no `i`, `l`, `o`, or `u`.
    expect(`${hostedId().slice(0, 31)}i`).not.toBeHostedId();
    expect(undefined).not.toBeHostedId();
  });

  test("a fixture id too long for the grammar fails at construction, not at the assertion", () => {
    expect(() => localIdForKey("messages", "a".repeat(20))).toThrow(/not a local id/);
  });
});

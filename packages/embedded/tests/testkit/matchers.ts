// fallow-ignore-file unused-file -- Vite loads this module through each project's `setupFiles`.
/**
 * Shared matchers, installed by every project that lists this file in `setupFiles`.
 *
 * @remarks
 * `toBeLocalId` is implemented from the id-grammar module itself, so an assertion about a local id
 * and the discriminator the product runs can never disagree. A hosted id belongs to the deployment
 * and the product has no discriminator for it, so `toBeHostedId` reads Convex's own grammar from
 * `./id`, which is also what the hosted fixture constructor mints against.
 *
 * @internal
 */
import { expect } from "vite-plus/test";

import { isLocalIdForTable, isLocalIdShape, tableFromId } from "../../src/runtime/doc";
import { isHostedIdShape } from "./id";

expect.extend({
  toBeHostedId(received: unknown) {
    // Asking only that an id is not local passes `""`, `"undefined"`, and a truncated local id
    // alike, which is the bug this matcher exists to catch one level up: it could not tell a real
    // hosted id from a corrupted one.
    const shaped = typeof received === "string" && isHostedIdShape(received);
    return {
      pass: shaped,
      message: () =>
        `expected ${JSON.stringify(received)} ${shaped ? "not " : ""}to be a hosted id, meaning 32 characters of Convex's base32 alphabet`,
    };
  },
  toBeLocalId(received: unknown, table?: string) {
    if (typeof received !== "string") {
      return { pass: false, message: () => `expected a string id, received ${typeof received}` };
    }
    const shaped =
      table === undefined ? isLocalIdShape(received) : isLocalIdForTable(table, received);
    return {
      pass: shaped,
      message: () =>
        `expected ${JSON.stringify(received)} ${shaped ? "not " : ""}to be a local id${
          table === undefined
            ? ""
            : ` for ${table}, but its table is ${JSON.stringify(tableFromId(received))}`
        }`,
    };
  },
});

declare global {
  // `JestAssertion` extends this global interface, which is the only augmentation point vite-plus
  // 0.1.24 exposes: its own `Matchers` is re-exported from a private chunk and cannot be merged.
  // The parameter list must match the upstream declaration exactly, `{}` default included.
  // eslint-disable-next-line @typescript-eslint/no-namespace, @typescript-eslint/no-empty-object-type
  namespace jest {
    interface Matchers<R, T = {}> {
      toBeHostedId(): R;
      toBeLocalId(table?: string): R;
    }
  }
}

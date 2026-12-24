import { ConvexError, type Value } from "convex/values";

import type { HeldAnswer, Refused } from "../../src/component/sequenced/answers";

/** What the oracle's own deployment throws to roll a record's run back: the declared arguments its
 * next run is handed, or its refusal (docs/spec/fields/log.yaml, Prepared). */
export type Unpush =
  | {
      readonly kind: "argued";
      readonly counter: number;
      readonly values: readonly { readonly argument: string; readonly value: Value }[];
    }
  | {
      readonly kind: "refused";
      readonly counter: number;
      readonly error: Refused;
      readonly held: readonly HeldAnswer[];
    };

/** {@link Unpush}, thrown: a `ConvexError`, for a component's function answers any other throw
 * `EMBEDDED_INVARIANT` (`component/server.ts`). */
export class Unpushed extends ConvexError<string> {
  constructor(readonly unpush: Unpush) {
    super(`oracle: record #${unpush.counter} rolled back, ${unpush.kind}`);
  }
}

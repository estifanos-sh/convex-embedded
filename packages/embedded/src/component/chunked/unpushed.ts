import { ConvexError, type Value } from "convex/values";

import type { HeldAnswer, Refused } from "../sequenced/answers";
import { record } from "../../lib/record";
import { decodeValue } from "../../runtime/context/values";
import type { Prepared as Carried, Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Stale } from "../../../../../docs/spec/runtime/meta.yaml";

/** A record's declared argument as the push hands its run again: `render(S + ops)`. */
export interface Argued {
  readonly argument: string;
  readonly value: Value;
}

/** Why `fields.push` ended its caller's run, which rolls back whole with its handlers' effects:
 * `argued`, the record `counter`'s declared arguments are not `render(S + ops)`, which its run takes
 * once more ({@link Carried}); `refused`, its held fields refuse it, as its receipt answers it;
 * `held`, a wait helps its run; `unsnapshot`, its stale snapshot is not the transaction's own
 * ({@link Stale}, {@link Snapshot}). */
export type Unpush =
  | { readonly kind: "argued"; readonly counter: number; readonly values: readonly Argued[] }
  | {
      readonly kind: "refused";
      readonly counter: number;
      readonly error: Refused;
      readonly held: readonly HeldAnswer[];
    }
  | { readonly kind: "held" }
  | { readonly kind: "unsnapshot" };

/** {@link Unpush} as it crosses from the component, the deployment's own data, never a client's. */
export class Unpushed {
  static encode(this: void, unpush: Unpush): ConvexError<{ embeddedUnpushed: Value }> {
    return new ConvexError({
      embeddedUnpushed:
        unpush.kind === "argued"
          ? {
              kind: unpush.kind,
              counter: unpush.counter,
              values: unpush.values.map(({ argument, value }) => ({ argument, value })),
            }
          : unpush.kind === "refused"
            ? {
                kind: unpush.kind,
                counter: unpush.counter,
                error: { ...unpush.error },
                held: unpush.held.map((answer) => ({ ...answer })),
              }
            : { kind: unpush.kind },
    });
  }

  static decode(this: void, error: unknown): Unpush | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data = record(record(error.data)?.embeddedUnpushed);
    switch (data?.kind) {
      case "held":
      case "unsnapshot":
        return { kind: data.kind };
      case "argued": {
        if (typeof data.counter !== "number" || !Array.isArray(data.values)) return undefined;
        const values: Argued[] = [];
        for (const each of data.values) {
          const argued = record(each);
          const value = decodeValue(argued?.value);
          if (typeof argued?.argument !== "string" || value === undefined) return undefined;
          values.push({ argument: argued.argument, value });
        }
        return { kind: "argued", counter: data.counter, values };
      }
      case "refused": {
        const refused = Unpushed.#refused(data.error);
        if (typeof data.counter !== "number" || refused === undefined || !Array.isArray(data.held))
          return undefined;
        const held: HeldAnswer[] = [];
        for (const each of data.held) {
          const answer = Unpushed.#answer(each);
          if (answer === undefined) return undefined;
          held.push(answer);
        }
        return { kind: "refused", counter: data.counter, error: refused, held };
      }
      default:
        return undefined;
    }
  }

  static #refused(this: void, input: unknown): Refused | undefined {
    const data = record(input);
    if (data?.code === "EMBEDDED_REJECTED")
      return {
        code: data.code,
        ...(typeof data.reason === "string" ? { reason: data.reason } : {}),
      };
    if (data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded")
      return {
        code: data.code,
        refusal: data.refusal,
        ...(typeof data.reason === "string" ? { reason: data.reason } : {}),
      };
    return undefined;
  }

  static #answer(this: void, input: unknown): HeldAnswer | undefined {
    const data = record(input);
    switch (data?.verdict) {
      case "applied":
        return { verdict: "applied" };
      case "refused":
        return typeof data.code === "string" ? { verdict: "refused", code: data.code } : undefined;
      case "replaced":
        return data.correction instanceof ArrayBuffer
          ? { verdict: "replaced", correction: data.correction }
          : data.correction === undefined
            ? { verdict: "replaced" }
            : undefined;
      default:
        return undefined;
    }
  }
}

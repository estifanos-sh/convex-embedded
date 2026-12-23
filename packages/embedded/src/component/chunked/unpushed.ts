import { ConvexError, type Value } from "convex/values";

import type { HeldAnswer, Refused } from "../sequenced/answers";
import { record } from "../../lib/record";
import { decodeValue } from "../../runtime/context/values";
import type { Prepared as Carried, Snapshot } from "../../../../../docs/spec/fields/log.yaml";
import type { Stale } from "../../../../../docs/spec/runtime/meta.yaml";

export interface Argued {
  readonly argument: string;
  readonly value: Value;
}

/** {@link Carried}, {@link Stale}, {@link Snapshot} */
export type Unpush =
  | { readonly kind: "argued"; readonly counter: number; readonly values: readonly Argued[] }
  | {
      readonly kind: "refused";
      readonly counter: number;
      readonly error: Refused;
      readonly held: readonly HeldAnswer[];
    }
  | { readonly kind: "held" }
  | { readonly kind: "unsnapshot" }
  /** docs/spec/storage/outbox.md, Twice */
  | { readonly kind: "forwarded"; readonly value: Value }
  | { readonly kind: "reclaimed" };

/** {@link Unpush} */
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
            : unpush.kind === "forwarded"
              ? { kind: unpush.kind, value: unpush.value }
              : { kind: unpush.kind },
    });
  }

  static decode(this: void, error: unknown): Unpush | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data = record(record(error.data)?.embeddedUnpushed);
    switch (data?.kind) {
      case "held":
      case "unsnapshot":
      case "reclaimed":
        return { kind: data.kind };
      case "forwarded": {
        const value = decodeValue(data.value);
        return value === undefined ? undefined : { kind: data.kind, value };
      }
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

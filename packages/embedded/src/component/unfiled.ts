import { ConvexError, type Value } from "convex/values";

import type { HeldAnswer, Refused } from "./sequenced/answers";
import type { Claim, Deferral, Judgment, Thrown } from "../server/batch";
import { record } from "../lib/record";
import { decodeValue } from "../runtime/context/values";
import type { Hold } from "../../../../docs/spec/fields/log.yaml";
import type { Resent } from "../../../../docs/spec/sync/push.yaml";

/** {@link Hold}, {@link Resent} */
export type Unfile =
  | { readonly kind: "prepared"; readonly step: Value }
  | { readonly kind: "thrown"; readonly thrown: Thrown }
  | { readonly kind: "judged"; readonly judgment: Judgment };

/** {@link Unfile} */
export class Unfiled {
  static encode(this: void, unfile: Unfile): ConvexError<{ embeddedUnfiled: Value }> {
    switch (unfile.kind) {
      case "prepared":
        return new ConvexError({ embeddedUnfiled: { kind: unfile.kind, step: unfile.step } });
      case "thrown": {
        const { error, audiences, argued, files } = unfile.thrown;
        return new ConvexError({
          embeddedUnfiled: {
            kind: unfile.kind,
            error: Unfiled.#error(error),
            audiences: audiences.map(({ table, row, refuse, message }) => ({
              table,
              row,
              refuse: [...refuse],
              message,
            })),
            argued: argued.map(({ argument, digest }) => ({ argument, digest })),
            files: files.map(({ ordinal, storageId, sha256, size }) => ({
              ordinal,
              storageId,
              sha256,
              size,
            })),
          },
        });
      }
      case "judged":
        return new ConvexError({
          embeddedUnfiled: { kind: unfile.kind, judgment: Unfiled.#judgment(unfile.judgment) },
        });
    }
  }

  static decode(this: void, error: unknown): Unfile | undefined {
    if (!(error instanceof ConvexError)) return undefined;
    const data = record(record(error.data)?.embeddedUnfiled);
    switch (data?.kind) {
      case "prepared": {
        const step = decodeValue(data.step);
        return step === undefined ? undefined : { kind: data.kind, step };
      }
      case "thrown": {
        const error = Unfiled.#refused(data.error);
        if (error === undefined) return undefined;
        const audiences = Unfiled.#audiences(data.audiences);
        if (audiences === undefined) return undefined;
        const argued = Unfiled.#argued(data.argued);
        if (argued === undefined) return undefined;
        const files = Unfiled.#files(data.files);
        if (files === undefined) return undefined;
        return { kind: data.kind, thrown: { error, audiences, argued, files } };
      }
      case "judged": {
        const judgment = Unfiled.#judged(data.judgment);
        return judgment === undefined ? undefined : { kind: data.kind, judgment };
      }
      default:
        return undefined;
    }
  }

  static #judgment(this: void, judgment: Judgment): Value {
    switch (judgment.kind) {
      case "stale":
      case "again":
        return { kind: judgment.kind };
      case "refused":
        return {
          kind: judgment.kind,
          error: Unfiled.#error(judgment.error),
          ...(judgment.held === undefined
            ? {}
            : {
                held: judgment.held.map(({ verdict, code }) => ({
                  verdict,
                  ...(code === undefined ? {} : { code }),
                })),
              }),
        };
      case "held":
        return { kind: judgment.kind, wait: { ...judgment.wait } };
    }
  }

  static #judged(this: void, input: unknown): Judgment | undefined {
    const judgment = record(input);
    switch (judgment?.kind) {
      case "stale":
      case "again":
        return { kind: judgment.kind };
      case "refused": {
        const error = Unfiled.#refused(judgment.error);
        const held = Unfiled.#held(judgment.held);
        return error === undefined || held === null
          ? undefined
          : { kind: judgment.kind, error, ...(held === undefined ? {} : { held }) };
      }
      case "held": {
        const wait = record(judgment.wait);
        return typeof wait?.table !== "string" ||
          typeof wait.rowId !== "string" ||
          typeof wait.ts !== "bigint" ||
          typeof wait.seq !== "number" ||
          typeof wait.backlog !== "number"
          ? undefined
          : {
              kind: judgment.kind,
              wait: {
                table: wait.table,
                rowId: wait.rowId,
                ts: wait.ts,
                seq: wait.seq,
                backlog: wait.backlog,
              },
            };
      }
      default:
        return undefined;
    }
  }

  /** `null` where `input` is no list of held fields' refusals, the only verdicts a judgment
   * carries. */
  static #held(this: void, input: unknown): HeldAnswer[] | null | undefined {
    if (input === undefined) return undefined;
    if (!Array.isArray(input)) return null;
    const out: HeldAnswer[] = [];
    for (const each of input) {
      const held = record(each);
      if (held?.verdict !== "refused" || typeof held.code !== "string") return null;
      out.push({ verdict: held.verdict, code: held.code });
    }
    return out;
  }

  static #error(this: void, { code, refusal, reason, data }: Refused): Value {
    const value = decodeValue(data);
    return {
      code,
      ...(refusal === undefined ? {} : { refusal }),
      ...(reason === undefined ? {} : { reason }),
      ...(value === undefined ? {} : { data: value }),
    };
  }

  static #audiences(this: void, input: unknown): Deferral["root"][] | undefined {
    if (!Array.isArray(input)) return undefined;
    const out: Deferral["root"][] = [];
    for (const each of input) {
      const root = record(each);
      const refuse: Deferral["root"]["refuse"] = [];
      for (const rooted of Array.isArray(root?.refuse) ? root.refuse : [undefined])
        if (rooted === "keyed" || rooted === "keyless" || rooted === "unrooted")
          refuse.push(rooted);
        else return undefined;
      if (
        typeof root?.table !== "string" ||
        typeof root.row !== "string" ||
        typeof root.message !== "string"
      )
        return undefined;
      out.push({ table: root.table, row: root.row, refuse, message: root.message });
    }
    return out;
  }

  static #argued(this: void, input: unknown): { argument: string; digest: string }[] | undefined {
    if (!Array.isArray(input)) return undefined;
    const out: { argument: string; digest: string }[] = [];
    for (const each of input) {
      const argued = record(each);
      if (typeof argued?.argument !== "string" || typeof argued.digest !== "string")
        return undefined;
      out.push({ argument: argued.argument, digest: argued.digest });
    }
    return out;
  }

  static #files(this: void, input: unknown): Claim[] | undefined {
    if (!Array.isArray(input)) return undefined;
    const out: Claim[] = [];
    for (const each of input) {
      const claim = record(each);
      if (
        typeof claim?.ordinal !== "number" ||
        typeof claim.storageId !== "string" ||
        typeof claim.sha256 !== "string" ||
        typeof claim.size !== "number"
      )
        return undefined;
      out.push({
        ordinal: claim.ordinal,
        storageId: claim.storageId,
        sha256: claim.sha256,
        size: claim.size,
      });
    }
    return out;
  }

  static #refused(this: void, input: unknown): Refused | undefined {
    const error = record(input);
    const reason = typeof error?.reason === "string" ? { reason: error.reason } : {};
    const data = error?.data === undefined ? {} : { data: error.data };
    if (error?.code === "EMBEDDED_REJECTED") return { code: error.code, ...reason, ...data };
    if (error?.code === "EMBEDDED_INADMISSIBLE" && error.refusal === "limitExceeded")
      return { code: error.code, refusal: error.refusal, ...reason, ...data };
    return undefined;
  }
}

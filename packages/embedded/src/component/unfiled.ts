import { ConvexError, type Value } from "convex/values";

import type { HeldAnswer, Refused } from "./sequenced/answers";
import type { Claim, Deferral, Judgment, Thrown } from "../server/batch";
import { record } from "../lib/record";
import { decodeValue } from "../runtime/context/values";
import type { Hold, Prepared } from "../../../../docs/spec/fields/log.yaml";

/** {@link Hold}, {@link Prepared} */
export type Unfile =
  | { readonly kind: "prepared"; readonly step: Value }
  | { readonly kind: "thrown"; readonly thrown: Thrown; readonly wrote: boolean }
  | { readonly kind: "judged"; readonly judgment: Judgment; readonly admission?: Value }
  /** docs/spec/sync/push.yaml, Refused */
  | {
      readonly kind: "short";
      readonly stood: number;
      readonly ended?: Ended | undefined;
    }
  /** docs/spec/sync/push.yaml, Refused */
  | { readonly kind: "alone"; readonly wrote: boolean };

export type Ended =
  | { readonly kind: "judged"; readonly judgment: Judgment }
  | { readonly kind: "thrown"; readonly thrown: Thrown };

/** {@link Unfile} */
export class Unfiled {
  static encode(this: void, unfile: Unfile): ConvexError<{ embeddedUnfiled: Value }> {
    const { stackTraceLimit } = Error;
    Error.stackTraceLimit = 0;
    try {
      return new ConvexError({ embeddedUnfiled: Unfiled.#value(unfile) });
    } finally {
      Error.stackTraceLimit = stackTraceLimit;
    }
  }

  static #value(this: void, unfile: Unfile): Value {
    switch (unfile.kind) {
      case "prepared":
        return { kind: unfile.kind, step: unfile.step };
      case "thrown":
        return {
          kind: unfile.kind,
          thrown: Unfiled.#thrown(unfile.thrown),
          wrote: unfile.wrote,
        };
      case "short":
        return {
          kind: unfile.kind,
          stood: unfile.stood,
          ...(unfile.ended === undefined ? {} : { ended: Unfiled.#ended(unfile.ended) }),
        };
      case "alone":
        return { kind: unfile.kind, wrote: unfile.wrote };
      case "judged":
        return {
          kind: unfile.kind,
          judgment: Unfiled.#judgment(unfile.judgment),
          ...(unfile.admission === undefined ? {} : { admission: unfile.admission }),
        };
    }
  }

  static decode(this: void, input: unknown): Unfile | undefined {
    const data = record(record(input instanceof ConvexError ? input.data : input)?.embeddedUnfiled);
    switch (data?.kind) {
      case "prepared": {
        const step = decodeValue(data.step);
        return step === undefined ? undefined : { kind: data.kind, step };
      }
      case "thrown": {
        const thrown = Unfiled.#threw(data.thrown);
        return thrown === undefined
          ? undefined
          : { kind: data.kind, thrown, wrote: data.wrote === true };
      }
      case "short": {
        const { kind, stood } = data;
        if (typeof stood !== "number") return undefined;
        if (data.ended === undefined) return { kind, stood };
        const ended = Unfiled.#cut(data.ended);
        return ended === undefined ? undefined : { kind, stood, ended };
      }
      case "alone":
        return typeof data.wrote === "boolean" ? { kind: data.kind, wrote: data.wrote } : undefined;
      case "judged": {
        const judgment = Unfiled.#judged(data.judgment);
        const admission = decodeValue(data.admission);
        return judgment === undefined
          ? undefined
          : { kind: data.kind, judgment, ...(admission === undefined ? {} : { admission }) };
      }
      default:
        return undefined;
    }
  }

  static #thrown(this: void, { error, audiences, argued, files }: Thrown): Value {
    return {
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
    };
  }

  static #threw(this: void, input: unknown): Thrown | undefined {
    const thrown = record(input);
    const error = Unfiled.#refused(thrown?.error);
    const audiences = Unfiled.#audiences(thrown?.audiences);
    const argued = Unfiled.#argued(thrown?.argued);
    const files = Unfiled.#files(thrown?.files);
    return error === undefined ||
      audiences === undefined ||
      argued === undefined ||
      files === undefined
      ? undefined
      : { error, audiences, argued, files };
  }

  static #ended(this: void, ended: Ended): Value {
    return ended.kind === "judged"
      ? { kind: ended.kind, judgment: Unfiled.#judgment(ended.judgment) }
      : { kind: ended.kind, thrown: Unfiled.#thrown(ended.thrown) };
  }

  static #cut(this: void, input: unknown): Ended | undefined {
    const ended = record(input);
    if (ended?.kind === "thrown") {
      const thrown = Unfiled.#threw(ended.thrown);
      return thrown === undefined ? undefined : { kind: ended.kind, thrown };
    }
    const judgment = ended?.kind === "judged" ? Unfiled.#judged(ended.judgment) : undefined;
    return judgment === undefined ? undefined : { kind: "judged", judgment };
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
      default:
        return undefined;
    }
  }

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

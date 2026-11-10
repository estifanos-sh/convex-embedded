import { ConvexError, type ValidatorJSON, type Value } from "convex/values";

import { hashValue } from "../lib/hash";
import { Domain } from "../lib/domain";
import { Lineage, type Positions } from "../component/sequenced/lineage";
import { EmbeddedInadmissibleError, hostedError } from "../lib/error";
import { validateJson } from "../client/validate";
import { fieldValue } from "../schema/field";
import { Fits } from "../sequence/fits";
import type { Kind } from "../sequence/schema";
import type { PushedField } from "./batch";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import type {
  Faithful,
  Once,
  Removed,
  Written as WrittenLaw,
} from "../../../../docs/spec/fields/log.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type { Unhosted } from "../../../../docs/spec/fields/lineage.yaml";

export interface Written {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: Kind | undefined;
  readonly inserted: boolean;
  /** {@link Removed} */
  readonly written: Value | undefined;
  readonly value: Value | undefined;
}

export type Entry = Omit<Written, "written">;

export interface Hosting {
  readonly field: string;
  readonly owner: { readonly table: string; readonly rowId: string; readonly name: string };
  readonly kind: Kind | undefined;
  readonly head?: Value;
  readonly headDigest?: string;
  readonly held?: Value;
  readonly heads?: Positions[];
  readonly written?: Value;
  readonly ids?: Positions[];
  readonly digest: string;
}

/** {@link WrittenLaw} */
export type Verdict =
  | (Written & {
      readonly verdict: "merge" | "head";
      readonly at?: number;
      readonly cap?: string;
      readonly upTo?: bigint;
    })
  | {
      readonly verdict: "refused";
      readonly table: string;
      readonly rowId: string;
      readonly field: string;
      readonly ref: string;
      readonly kind: Kind | undefined;
      readonly at: number;
      readonly cap?: string;
      readonly upTo?: bigint;
    };

/** {@link Once} */
export class Writes {
  constructor(
    private readonly capture: Capture,
    private readonly installation: Installation,
  ) {}

  async entries(): Promise<Entry[]> {
    const { ledger } = this.capture;
    const out: Entry[] = [];
    const entries = [
      ...(await ledger.initializers()).map(({ rowId, ...entry }) => ({
        ...entry,
        rowId,
        inserted: true,
      })),
      ...(await ledger.merged()).map(({ id, ...entry }) => ({
        ...entry,
        rowId: id,
        inserted: false,
      })),
    ];
    for (const { table, rowId, field, value, inserted } of entries) {
      const kind = this.installation.kinds.get(table)?.get(field);
      const held = value as Value;
      const ref = Lineage.ref(table, rowId, field);
      if (held === null) {
        if (!inserted) out.push({ table, rowId, field, ref, kind, inserted, value: undefined });
        continue;
      }
      this.#check(table, field, kind, held);
      out.push({ table, rowId, field, ref, kind, inserted, value: held });
    }
    return out;
  }

  async list(): Promise<Written[]> {
    const { lineages } = this.capture;
    const out: Written[] = [];
    for (const entry of await this.entries()) {
      const { table, rowId, field, ref, inserted, value } = entry;
      const base = inserted || value === undefined ? null : await this.capture.base(table, rowId);
      out.push({
        ...entry,
        written:
          value === undefined
            ? undefined
            : await lineages.lineage(
                table,
                field,
                value,
                ref,
                base === null ? undefined : fieldValue(base, field),
              ),
      });
    }
    return out;
  }

  /** {@link Unhosted} */
  async hosting(entry: Entry): Promise<Hosting> {
    const { table, rowId, field, ref, kind, value } = entry;
    const { lineages } = this.capture;
    const head = await this.#held(entry);
    const based = head === undefined ? undefined : lineages.placed(table, field, head);
    const written = value === undefined ? undefined : lineages.placed(table, field, value);
    return {
      field: ref,
      owner: { table, rowId, name: field },
      kind,
      ...(head === undefined || based === undefined
        ? {}
        : {
            head: based.value,
            headDigest: hashValue(Domain.PLAIN, head),
            ...(based.value === head ? {} : { held: head }),
            ...(based.ids.length === 0 ? {} : { heads: based.ids }),
          }),
      ...(written === undefined
        ? {}
        : { written: written.value, ...(written.ids.length === 0 ? {} : { ids: written.ids }) }),
      digest: hashValue(Domain.PLAIN, value ?? null),
    };
  }

  async #held({ table, rowId, field, inserted }: Entry): Promise<Value | undefined> {
    if (inserted) return undefined;
    const row = await this.capture.base(table, rowId);
    if (row === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${rowId}`);
    return fieldValue(row, field) as Value | undefined;
  }

  async head(written: Entry): Promise<{ value: Value; digest: string; hosted: Value } | undefined> {
    const held = await this.#held(written);
    return held === undefined
      ? undefined
      : {
          value: await this.capture.lineages.lineage(
            written.table,
            written.field,
            held,
            written.ref,
            held,
          ),
          digest: hashValue(Domain.PLAIN, held),
          hosted: held,
        };
  }

  /** {@link WrittenLaw}, {@link Faithful} */
  async verdicts(
    pushed: readonly PushedField[],
    names: (table: string, rowId: string) => string,
  ): Promise<Verdict[]> {
    const carried = new Map(
      pushed.map((field, at) => [
        Lineage.ref(field.table, names(field.table, field.rowId), field.field),
        { ...field, at },
      ]),
    );
    const out: Verdict[] = [];
    for (const written of await this.list()) {
      const held = carried.get(written.ref);
      carried.delete(written.ref);
      if (held === undefined && written.value === undefined) {
        if ((await this.#held(written)) === undefined) continue;
      }
      const bound = {
        ...(held?.cap === undefined ? {} : { cap: held.cap }),
        ...(held?.upTo === undefined ? {} : { upTo: held.upTo }),
      };
      if (
        held !== undefined &&
        hashValue(Domain.PLAIN, written.written ?? null) === held.digest &&
        (await this.capture.faithful(held, written.rowId, written.inserted, written.value))
      )
        out.push({ ...written, ...bound, verdict: "merge", at: held.at });
      else
        out.push({
          ...written,
          ...bound,
          verdict: "head",
          ...(held === undefined ? {} : { at: held.at }),
        });
    }
    for (const [ref, { table, rowId, field, at, cap, upTo }] of carried)
      out.push({
        verdict: "refused",
        ...(cap === undefined ? {} : { cap }),
        ...(upTo === undefined ? {} : { upTo }),
        table,
        rowId: names(table, rowId),
        field,
        ref,
        kind: this.installation.kinds.get(table)?.get(field),
        at,
      });
    return out;
  }

  /** {@link FitsLaw} */
  #check(table: string, field: string, kind: Kind | undefined, value: Value): void {
    const definition = this.installation.mergeFields.get(table)?.get(field);
    const path = `${table}.${field}`;
    if (definition?.kind === "text") {
      if (definition.marks !== true && typeof value !== "string")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a string`);
    } else if (definition?.kind === "set") {
      if (!Array.isArray(value))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be an array of members`);
      for (const [at, member] of value.entries())
        this.#valid(member, definition.member, `${path}[${at}]`);
    } else if (definition?.kind === "doc") this.#valid(value, definition.projection, path);
    else if (definition?.kind === "count" && typeof value !== "number")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a number`);
    if (kind !== undefined) Writes.#limited(() => Fits.check(kind, value));
  }

  static #limited(this: void, fits: () => void): void {
    try {
      fits();
    } catch (error) {
      if (!(error instanceof EmbeddedInadmissibleError)) throw error;
      throw new ConvexError({
        code: "EMBEDDED_INADMISSIBLE",
        refusal: "limitExceeded",
        message: error.message,
      });
    }
  }

  #valid(value: unknown, validator: ValidatorJSON, path: string): void {
    try {
      validateJson(value, validator, path, this.capture);
    } catch (error) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        error instanceof Error ? error.message : String(error),
      );
    }
  }
}

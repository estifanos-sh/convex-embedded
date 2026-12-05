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
import { HeldKind } from "./held";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import type {
  Born,
  Faithful,
  Once,
  Written as WrittenLaw,
} from "../../../../docs/spec/fields/log.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type { Unhosted } from "../../../../docs/spec/fields/lineage.yaml";
import type { Patch } from "../../../../docs/spec/mutations/revisions.yaml";

export interface Entry {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: Kind | undefined;
  readonly inserted: boolean;
  readonly value: Value | undefined;
}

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

interface Bound {
  readonly cap?: string;
  readonly upTo?: bigint;
}

/** {@link WrittenLaw} */
export type Verdict =
  | (Entry & { readonly verdict: "merge"; readonly at: number } & Bound)
  | (Entry & { readonly verdict: "head"; readonly at?: number } & Bound)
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

  /** {@link Unhosted} */
  async hosting(entry: Entry): Promise<Hosting> {
    const { table, rowId, field, ref, kind, value } = entry;
    const { lineages } = this.capture;
    const head = entry.inserted ? undefined : await this.#held(entry);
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

  async #held({ table, rowId, field }: Entry): Promise<Value | undefined> {
    const row = await this.capture.base(table, rowId);
    if (row === null)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${rowId}`);
    return fieldValue(row, field);
  }

  /** {@link WrittenLaw}, {@link Faithful}: a field of a row the record inserted is bare, the row
   * its one copy, so it takes no verdict and a row carried for it is refused ({@link Born}). A
   * field a restore wrote last merges as its record's row where that row is the restore's edit at
   * its frontier, or where it carries none is not written: the restore's write is its device's
   * edit applied at head ({@link Patch}). */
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
    const entries = (await this.entries()).filter(
      (entry) => HeldKind.decode(entry.kind) === undefined && !entry.inserted,
    );
    await this.capture.frame(
      entries.flatMap(({ table, rowId, field, ref }) => {
        const held = carried.get(ref);
        return held === undefined || !this.capture.restored(table, rowId, field)
          ? []
          : [{ table: held.table, rowId: held.rowId, field: held.field, hosted: rowId }];
      }),
    );
    for (const entry of entries) {
      const held = carried.get(entry.ref);
      carried.delete(entry.ref);
      const restored = this.capture.restored(entry.table, entry.rowId, entry.field);
      if (held === undefined && restored) continue;
      if (held === undefined && entry.value === undefined) {
        if ((await this.#held(entry)) === undefined) continue;
      }
      const bound = {
        ...(held?.cap === undefined ? {} : { cap: held.cap }),
        ...(held?.upTo === undefined ? {} : { upTo: held.upTo }),
      };
      if (
        held !== undefined &&
        (await this.capture.faithful(held, entry.rowId, entry.value, restored))
      )
        out.push({ ...entry, ...bound, verdict: "merge", at: held.at });
      else
        out.push({
          ...entry,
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
      if (typeof value !== "string")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a string`);
    } else if (definition?.kind === "set") {
      if (!Array.isArray(value))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be an array of members`);
      for (const [at, member] of value.entries())
        this.#valid(member, definition.member, `${path}[${at}]`);
    } else if (
      definition?.kind === "object" ||
      definition?.kind === "list" ||
      definition?.kind === "tree"
    )
      this.#valid(value, definition.validator, path);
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

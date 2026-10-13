import type { ValidatorJSON, Value } from "convex/values";

import type { Based } from "../component/sequenced/answers";
import { Lineage } from "../component/sequenced/lineage";
import { hostedError } from "../lib/error";
import { validateJson } from "../runtime/validate";
import type { Kind } from "../sequence/schema";
import type { Bases } from "./bases";
import type { Capture } from "./capture";
import type { Installation } from "./installation";

/** One collaborative field a mutation wrote, as the component compiles it. */
export interface Written {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: Kind | undefined;
  /** The `B` its read stood on; absent for a field the mutation's insert starts. */
  readonly base?: Based | undefined;
  /** The value the mutation wrote last, each id inside it as its row's lineage id. */
  readonly written: Value;
}

/**
 * The collaborative fields a mutation wrote (AGENTS.md "Fields"): each field's last value, against
 * the `B` its first read (or, for a blind write, its write) stood on, and each field a row the
 * mutation inserted names, which starts empty at seq 0 under the row's lineage. A value its field
 * cannot hold is the caller's malformed input, refused as Convex refuses one.
 */
export class Writes {
  constructor(
    private readonly capture: Capture,
    private readonly source: Bases,
    private readonly installation: Installation,
  ) {}

  /**
   * Every field written, in the order its rows were written; `lineages` names a row this
   * mutation inserted for a device's insert by the id the device minted.
   */
  async list(lineages: ReadonlyMap<string, string> = new Map()): Promise<Written[]> {
    const out: Written[] = [];
    for (const { table, rowId, field, value } of this.capture.initializers()) {
      const kind = this.installation.kinds.get(table)?.get(field);
      const lineage = lineages.get(`${table}\u0000${rowId}`) ?? rowId;
      out.push({
        table,
        rowId,
        field,
        ref: Lineage.ref(table, lineage, field),
        kind,
        written: await this.#value(table, field, value),
      });
    }
    for (const { table, id, field, value } of this.capture.merged()) {
      const based = await this.source.based(table, id, field);
      if (based === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
      out.push({
        table,
        rowId: id,
        field,
        ref: based.ref,
        kind: this.installation.kinds.get(table)?.get(field),
        base: based.base,
        written: await this.#value(table, field, value),
      });
    }
    return out;
  }

  /** `value` checked against its field's declaration, each hosted id as its row's lineage id. */
  async #value(table: string, field: string, value: unknown): Promise<Value> {
    const definition = this.installation.mergeFields.get(table)?.get(field);
    const path = `${table}.${field}`;
    if (definition?.kind === "text") {
      if (definition.marks !== true && typeof value !== "string")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a string`);
    } else if (definition?.kind === "set") {
      if (!Array.isArray(value))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be an array of members`);
      for (const [at, member] of value.entries())
        Writes.#check(member, definition.member, `${path}[${at}]`);
    } else if (definition?.kind === "count" && typeof value !== "number")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a number`);
    return await this.capture.lineages.lineage(table, field, value as Value);
  }

  static #check(value: unknown, validator: ValidatorJSON, path: string): void {
    try {
      validateJson(value, validator, path);
    } catch (error) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        error instanceof Error ? error.message : String(error),
      );
    }
  }
}

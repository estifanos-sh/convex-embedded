import { ConvexError, type ValidatorJSON, type Value } from "convex/values";

import type { Based } from "../component/sequenced/answers";
import { Lineage } from "../component/sequenced/lineage";
import { Windows } from "../component/sequenced/windows";
import type { Window } from "../component/sequenced/windowed";
import type { Unnamed } from "../component/sequenced/unhosted";
import { EmbeddedInadmissibleError, hostedError } from "../lib/error";
import { validateJson } from "../client/validate";
import { Fits } from "../sequence/fits";
import type { Kind } from "../sequence/schema";
import type { Base, Bases } from "./bases";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import type { Once, Window as WindowLaw } from "../../../../docs/spec/fields/base.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";

/** One collaborative field a mutation wrote, as the component compiles it. */
export interface Written {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly lineage: string;
  readonly kind: Kind | undefined;
  /** The `B` its read stood on; absent for a field the mutation's insert starts. */
  readonly base?: Based | undefined;
  /** The value the mutation wrote last, each id inside it as its row's lineage id. */
  readonly written: Value;
  readonly windows?: readonly Window[];
  /** The hosted ids in `written` the compile names by `B`'s lineage ids. */
  readonly unnamed?: readonly Unnamed[];
}

/**
 * The collaborative fields a mutation wrote ({@link Once}): each field's last value, against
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
  async list(
    lineages: ReadonlyMap<string, string> = new Map(),
    windowed = false,
  ): Promise<Written[]> {
    const out: Written[] = [];
    for (const { table, rowId, field, value } of this.capture.ledger.initializers()) {
      const kind = this.installation.kinds.get(table)?.get(field);
      const lineage = lineages.get(`${table}\u0000${rowId}`) ?? rowId;
      out.push({
        table,
        rowId,
        field,
        ref: Lineage.ref(table, lineage, field),
        lineage,
        kind,
        written: await this.capture.lineages.lineage(
          table,
          field,
          this.#value(table, field, kind, Writes.#held(value)),
        ),
      });
    }
    for (const { table, id, field, value } of this.capture.ledger.merged()) {
      const kind = this.installation.kinds.get(table)?.get(field);
      const based = await this.source.based(table, id, field);
      if (based === undefined)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `field: document not found: ${id}`);
      out.push({
        table,
        rowId: id,
        field,
        ref: based.ref,
        lineage: this.source.lineage(table, id) ?? id,
        kind,
        base: based.base,
        ...(await this.#cut(table, field, kind, based, Writes.#held(value), windowed)),
      });
    }
    return out;
  }

  /** {@link WindowLaw} */
  async #cut(
    table: string,
    field: string,
    kind: Kind | undefined,
    based: Base,
    written: Value,
    windowed: boolean,
  ): Promise<{
    readonly written: Value;
    readonly windows?: readonly Window[];
    readonly unnamed?: readonly Unnamed[];
  }> {
    const { lineages } = this.capture;
    const { base } = based;
    if (kind === undefined || base.token === "" || base.state === undefined)
      return {
        written: await lineages.lineage(table, field, this.#value(table, field, kind, written)),
      };
    if (!windowed) {
      const { value, unnamed } = lineages.known(
        table,
        field,
        this.#value(table, field, kind, written),
      );
      return { written: value, ...(unnamed.length === 0 ? {} : { unnamed }) };
    }
    const read = await this.source.hosted(table, field, based);
    const cut = Windows.of(kind, read, written);
    try {
      this.#valid(table, field, cut.written);
    } catch (error) {
      this.#valid(table, field, written);
      throw error;
    }
    const bytes = await this.source.bytes(table, field, based, kind);
    Writes.#limited(() => {
      Fits.cut(kind, read, bytes, cut.written, cut.windows);
    });
    const { value, unnamed } = lineages.known(table, field, cut.written);
    return {
      written: value,
      windows: cut.windows,
      ...(unnamed.length === 0 ? {} : { unnamed }),
    };
  }

  static #held(this: void, value: unknown): Value {
    return value as Value;
  }

  /** {@link FitsLaw} */
  #value(table: string, field: string, kind: Kind | undefined, value: Value): Value {
    this.#valid(table, field, value);
    if (kind !== undefined) Writes.#limited(() => Fits.check(kind, value));
    return value;
  }

  #valid(table: string, field: string, value: Value): void {
    const definition = this.installation.mergeFields.get(table)?.get(field);
    const path = `${table}.${field}`;
    if (definition?.kind === "text") {
      if (definition.marks !== true && typeof value !== "string")
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a string`);
    } else if (definition?.kind === "set") {
      if (!Array.isArray(value))
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be an array of members`);
      for (const [at, member] of value.entries())
        this.#check(member, definition.member, `${path}[${at}]`);
    } else if (definition?.kind === "doc") this.#check(value, definition.projection, path);
    else if (definition?.kind === "count" && typeof value !== "number")
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `${path} must be a number`);
  }

  /**
   * A write held to its field's bounds (`fits`) before it crosses to the component, whose
   * arguments Convex bounds as it bounds any value: past one, the write is refused `limitExceeded`
   * naming the bound, as the device and the component's compile refuse it.
   */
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

  #check(value: unknown, validator: ValidatorJSON, path: string): void {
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

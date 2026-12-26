import type { ValidatorJSON, Value } from "convex/values";

import { Lineage } from "../component/sequenced/lineage";
import { EmbeddedInadmissibleError, hostedError, inadmissible } from "../lib/error";
import { worded, validateJson } from "../client/validate";
import { checkFits } from "../sequence/fits";
import type { Kind } from "../sequence/schema";
import type { Capture } from "./capture";
import type { Installation } from "./installation";
import type { Once } from "../../../../docs/spec/fields/log.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type { Schema } from "../../../../docs/spec/fields/kinds.yaml";

export interface Entry {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly ref: string;
  readonly kind: Kind | undefined;
  readonly inserted: boolean;
  readonly value: Value | undefined;
}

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
    for (const { table, rowId, field, value: held, inserted } of entries) {
      const kind = this.installation.kinds.get(table)?.get(field);
      const ref = Lineage.ref(table, rowId, field);
      if (held === null) {
        if (!inserted) out.push({ table, rowId, field, ref, kind, inserted, value: undefined });
        continue;
      }
      this.check(table, field, held);
      out.push({ table, rowId, field, ref, kind, inserted, value: held });
    }
    return out;
  }

  /** {@link FitsLaw} */
  fits(table: string, field: string, value: Value): void {
    const kind = this.installation.kinds.get(table)?.get(field);
    if (kind !== undefined) Writes.#limited(() => checkFits(kind, value));
  }

  /** {@link Schema} */
  check(table: string, field: string, value: Value): void {
    const definition = this.installation.mergeFields.get(table)?.get(field);
    const valid = (validator: ValidatorJSON) => this.#valid(value, validator, table, `.${field}`);
    if (definition?.kind === "text") valid({ type: "string" });
    else if (definition?.kind === "set") valid({ type: "array", value: definition.member });
    else if (
      definition?.kind === "object" ||
      definition?.kind === "list" ||
      definition?.kind === "tree"
    )
      valid(definition.validator);
    else if (definition?.kind === "count") valid({ type: "number" });
    this.fits(table, field, value);
  }

  static #limited(this: void, fits: () => void): void {
    try {
      fits();
    } catch (error) {
      if (!(error instanceof EmbeddedInadmissibleError)) throw error;
      throw inadmissible("limitExceeded", error.message);
    }
  }

  #valid(value: unknown, validator: ValidatorJSON, table: string, path: string): void {
    try {
      validateJson(value, validator, worded.document(table), this.capture, path);
    } catch (error) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        error instanceof Error ? error.message : String(error),
      );
    }
  }
}

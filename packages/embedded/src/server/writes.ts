import type { ValidatorJSON, Value } from "convex/values";

import { EmbeddedInadmissibleError, hostedError, inadmissible } from "../lib/error";
import { worded, validateJson, type HostedIds } from "../client/validate";
import { checkFits } from "../sequence/fits";
import { encodeValidator, richValidator } from "../schema/meta";
import { reach } from "../contract/reach";
import { Veiled } from "./veiled";
import type { Installation } from "./installation";
import type { Once } from "../../../../docs/spec/fields/log.yaml";
import type { Fits as FitsLaw } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type { Schema } from "../../../../docs/spec/fields/kinds.yaml";
import type { Unindexed } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Once} */
export class Writes {
  constructor(
    private readonly ids: HostedIds,
    private readonly installation: Installation,
  ) {}

  present(table: string, field: string, held: unknown, optional: boolean): void {
    if (held === null || (held === undefined && !optional))
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        reach(held === null ? "nulled" : "required", `${table}.${field}`),
      );
  }

  /** {@link Unindexed} */
  veils(
    value: Record<string, unknown>,
    current: Record<string, unknown> | null,
    field: string,
  ): boolean {
    const written = value[field] === undefined ? current?.[field] : value[field];
    return Veiled.decode(written) !== undefined;
  }

  /** {@link FitsLaw} */
  #fits(table: string, field: string, value: Value): void {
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
    else if (definition?.kind === "rich") valid(encodeValidator(richValidator()));
    this.#fits(table, field, value);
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
      validateJson(value, validator, worded.document(table), this.ids, path);
    } catch (error) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        error instanceof Error ? error.message : String(error),
      );
    }
  }
}

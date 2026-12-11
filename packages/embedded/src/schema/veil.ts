import type { GenericValidator } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Audience, Call, File } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Audience} {@link Call} */
export class Veil {
  #placed: { readonly table: string; readonly field: string } | undefined;

  constructor(
    readonly validator: GenericValidator,
    readonly audience: string,
  ) {}

  /** {@link File} */
  get file(): boolean {
    return this.validator.kind === "id" && this.validator.tableName === "_storage";
  }

  /** {@link Call} */
  get placed(): { readonly table: string; readonly field: string } | undefined {
    return this.#placed;
  }

  place(table: string, field: string): void {
    const placed = this.#placed;
    if (placed !== undefined && (placed.table !== table || placed.field !== field))
      throw new EmbeddedDefinitionError(
        `one e.sealed validator sits at ${placed.table}.${placed.field} and ${table}.${field}: declare one for each sealed field`,
      );
    this.#placed = { table, field };
  }
}

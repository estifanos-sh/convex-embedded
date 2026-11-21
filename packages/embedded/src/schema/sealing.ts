import type { GenericValidator } from "convex/values";

import { EmbeddedDefinitionError } from "../lib/error";
import type { Call, File } from "../../../../docs/spec/fields/sealed.yaml";

/**
 * What `e.sealed` marks a validator with: its plaintext's validator, the field naming its
 * audience, and the one table field it sits at, which the schema places once it is defined. A
 * sealed argument declared with the same validator binds that table and field ({@link Call}).
 */
export class Sealing {
  #placed: { readonly table: string; readonly field: string } | undefined;

  constructor(
    readonly validator: GenericValidator,
    readonly audience: string,
  ) {}

  /**
   * Whether it seals a file: a `v.id("_storage")` held plain, the bytes it names sealed in its
   * place ({@link File}).
   */
  get file(): boolean {
    return this.validator.kind === "id" && this.validator.tableName === "_storage";
  }

  /** The table field this validator sits at, once a schema placed it. */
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

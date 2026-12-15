import type { GenericDatabaseReader, GenericDataModel } from "convex/server";
import type { PropertyValidators, ValidatorJSON } from "convex/values";

import { validateJson } from "../client/validate";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Reader } from "../lib/reader";
import { readHeader, readNamed } from "../lib/sealed";
import { Suite } from "../lib/suite";
import { encodeValidator, sealedArguments } from "../schema/meta";
import type { EmbeddedSchemaPlacements } from "../schema/define";
import type { Audience, Call, Redacted, Suited } from "../../../../docs/spec/fields/sealed.yaml";

const TAG = 16;

/** {@link Redacted} */
export class SealedArgs {
  readonly #named: readonly {
    readonly name: string;
    readonly audience: string;
    readonly inner: ValidatorJSON;
  }[];

  constructor(private readonly fields: PropertyValidators) {
    this.#named = Object.entries(sealedArguments(fields))
      .filter(([, sealing]) => !sealing.file)
      .map(([name, { audience, validator }]) => ({
        name,
        audience,
        inner: encodeValidator(validator),
      }));
  }

  /** {@link Redacted}, {@link Suited}, {@link Audience} */
  async ensure(
    db: GenericDatabaseReader<GenericDataModel>,
    keyed: EmbeddedSchemaPlacements["keyed"],
    authored: Record<string, unknown>,
  ): Promise<void> {
    const keyless = new Map<string, boolean>();
    for (const { name, audience, inner } of this.#named) {
      const value = authored[name];
      if (value === undefined && this.fields[name]?.isOptional === "optional") continue;
      if (SealedArgs.#envelope(value)) continue;
      const verdict =
        keyless.get(audience) ?? (await this.#keyless(db, keyed, audience, authored[audience]));
      keyless.set(audience, verdict);
      if (verdict) {
        try {
          validateJson(value, inner, name, {
            holds: (table, id) => db.normalizeId(table, id) !== null,
          });
        } catch (error) {
          if (error instanceof EmbeddedError) throw hostedError(error.code, error.message);
          throw error;
        }
        continue;
      }
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Argument ${name} is a sealed field: an Embedded client seals it at the call, and any other value is refused unread.`,
      );
    }
  }

  /** {@link Call} */
  envelopes(authored: Record<string, unknown>): ArrayBuffer[] {
    return this.#named.flatMap(({ name }) => {
      const value = authored[name];
      return value instanceof ArrayBuffer ? [value] : [];
    });
  }

  /** {@link Audience} */
  async #keyless(
    db: GenericDatabaseReader<GenericDataModel>,
    keyed: EmbeddedSchemaPlacements["keyed"],
    audience: string,
    row: unknown,
  ): Promise<boolean> {
    const validator = this.fields[audience];
    if (validator === undefined) return true;
    if (validator.kind !== "id" || typeof row !== "string") return false;
    const table = validator.tableName;
    const marked = keyed[table];
    const id = db.normalizeId(table, row);
    if (marked === undefined || id === null) return false;
    const doc = await db.get(table, id);
    return doc !== null && doc[marked.field] !== marked.keyed;
  }

  static #envelope(this: void, value: unknown): boolean {
    if (!(value instanceof ArrayBuffer)) return false;
    try {
      const bytes = new Uint8Array(value);
      if (Suite.decode(bytes) === undefined)
        throw unsuited("A sealed argument names a suite this version does not read.");
      const input = new Reader(bytes);
      readHeader(input);
      readNamed(input);
      input.take(TAG);
      return true;
    } catch (error) {
      if (error instanceof EmbeddedError) return false;
      throw error;
    }
  }
}

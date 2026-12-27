import type { PropertyValidators, ValidatorJSON } from "convex/values";

import { worded, validateJson } from "../client/validate";
import { EmbeddedError, hostedError, unsuited } from "../lib/error";
import { Minted } from "../lib/minted";
import { record } from "../lib/record";
import { Reader } from "../lib/reader";
import { readHeader, readNamed } from "../lib/sealed";
import { Suite } from "../lib/suite";
import { encodeValidator, sealedArguments } from "../schema/meta";
import type { Writer } from "./writer";
import type { Behind } from "../../../../docs/spec/storage/ids.md";
import type {
  Audience,
  Call,
  Redacted,
  Rooted,
  Suited,
} from "../../../../docs/spec/fields/sealed.yaml";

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

  /** {@link Rooted} */
  get audiences(): Readonly<Record<string, string>> {
    const audiences: Record<string, string> = {};
    for (const { audience } of this.#named) {
      const validator = this.fields[audience];
      if (validator?.kind === "id") audiences[audience] = validator.tableName;
    }
    return audiences;
  }

  /** {@link Redacted}, {@link Suited}, {@link Audience}, {@link Rooted}, {@link Behind} */
  async ensure(writer: Writer, authored: unknown): Promise<void> {
    const sent = record(authored) ?? {};
    for (const { name, audience, inner } of this.#named) {
      const value = sent[name];
      if (value === undefined && this.fields[name]?.isOptional === "optional") continue;
      if (SealedArgs.#envelope(value)) continue;
      const unsealed = `Argument ${name} is a sealed field: an Embedded client seals it at the call, and any other value is refused unread.`;
      const validator = this.fields[audience];
      if (
        validator !== undefined &&
        (validator.kind !== "id" || typeof sent[audience] !== "string")
      )
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", unsealed);
      let invalid: unknown;
      try {
        const holds = (table: string, id: string) =>
          Minted.owner(id) === table || writer.normalizeId(table, id) !== null;
        validateJson(value, inner, worded.argument, { holds }, `.${name}`);
      } catch (error) {
        invalid =
          error instanceof EmbeddedError ? hostedError(error.data.code, error.message) : error;
      }
      if (validator === undefined) {
        if (invalid !== undefined) throw invalid;
        continue;
      }
      const { named } = await writer.ids.bind({ named: sent[audience] });
      const id = writer.normalizeId(validator.tableName, String(named));
      if (invalid === undefined) {
        await writer.audiences.argued(validator.tableName, id, unsealed);
        continue;
      }
      throw id !== null && (await writer.audiences.keyless(validator.tableName, id))
        ? invalid
        : hostedError("EMBEDDED_INVALID_ARGUMENT", unsealed);
    }
  }

  /** {@link Rooted} */
  invalid(
    authored: Record<string, unknown>,
    holds: (table: string, id: string) => boolean,
  ): boolean {
    return this.#named.some(({ name, inner }) => {
      const value = authored[name];
      if (value === undefined || SealedArgs.#envelope(value)) return false;
      try {
        validateJson(value, inner, worded.argument, { holds });
        return false;
      } catch (error) {
        if (error instanceof EmbeddedError) return true;
        throw error;
      }
    });
  }

  /** {@link Call} */
  envelopes(authored: unknown): ArrayBuffer[] {
    const sent = record(authored) ?? {};
    return this.#named.flatMap(({ name }) => {
      const value = sent[name];
      return value instanceof ArrayBuffer ? [value] : [];
    });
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

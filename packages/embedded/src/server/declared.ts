import { asObjectValidator, v } from "convex/values";
import type { GenericValidator, PropertyValidators, ValidatorJSON } from "convex/values";

import { valueText } from "../client/shown";
import { worded } from "../client/validate";
import { Value } from "../client/value";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { declaredKinds, encodeValidator, redactedFields } from "../schema/meta";
import { SealedArgs } from "./sealed";
import { Transport } from "./transport";
import type { Analysis } from "../../../../docs/engineering/size.yaml";
import type { Argued } from "../../../../docs/spec/mutations/replay.yaml";
import type { Arguments } from "../../../../docs/spec/queries/watches.yaml";

/** docs/engineering/shape.yaml, Types */
export function callable<Context, Args>(
  handler: (...authored: never) => unknown,
): (ctx: Context, args: Args) => unknown;
export function callable(handler: unknown): unknown {
  return handler;
}

// docs/engineering/size.yaml, Analysis
/** {@link Analysis} */
export class Declared {
  #redacted: GenericValidator | undefined;
  #transport: GenericValidator | undefined;
  #sealed: SealedArgs | undefined;
  #kinds: Readonly<Record<string, string>> | undefined;
  #args: ValidatorJSON | undefined;
  #authored: ValidatorJSON | undefined;
  #returned: GenericValidator | undefined;
  #returns: ValidatorJSON | undefined;

  constructor(
    /** {@link Arguments} */
    private readonly fields: PropertyValidators | undefined,
    private readonly declaredReturns: PropertyValidators | GenericValidator | undefined,
  ) {}

  /** {@link Arguments} */
  get redacted(): GenericValidator {
    this.#redacted ??= this.fields === undefined ? v.any() : v.object(redactedFields(this.fields));
    return this.#redacted;
  }

  /** {@link Arguments} */
  get transport(): GenericValidator {
    this.#transport ??=
      this.fields === undefined
        ? v.any()
        : v.object({
            [Transport.FIELD]: v.any(),
            [Transport.ARGS]: v.any(),
          });
    return this.#transport;
  }

  /** {@link Argued} */
  argued(value: unknown): unknown {
    if (this.fields !== undefined && Value.plain(value) === undefined)
      throw new EmbeddedInvalidArgumentError(
        worded.argument(
          `Expected to receive an object as the function's argument. Instead received: ${valueText(value)}`,
        ),
      );
    return value;
  }

  get sealed(): SealedArgs {
    this.#sealed ??= new SealedArgs(this.fields ?? {});
    return this.#sealed;
  }

  get kinds(): Readonly<Record<string, string>> {
    this.#kinds ??= declaredKinds(this.fields ?? {});
    return this.#kinds;
  }

  get args(): ValidatorJSON {
    this.#args ??= encodeValidator(this.redacted);
    return this.#args;
  }

  /** {@link Arguments} */
  get authored(): ValidatorJSON {
    this.#authored ??= encodeValidator(this.fields === undefined ? v.any() : v.object(this.fields));
    return this.#authored;
  }

  get returned(): GenericValidator | undefined {
    if (this.declaredReturns === undefined) return undefined;
    this.#returned ??= asObjectValidator(this.declaredReturns);
    return this.#returned;
  }

  get returns(): ValidatorJSON | undefined {
    const returned = this.returned;
    if (returned === undefined) return undefined;
    this.#returns ??= encodeValidator(returned);
    return this.#returns;
  }
}

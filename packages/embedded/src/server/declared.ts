import { asObjectValidator, v } from "convex/values";
import type { GenericValidator, PropertyValidators, ValidatorJSON } from "convex/values";

import { declaredKinds, encodeValidator, redactedFields } from "../schema/meta";
import { SealedArgs } from "./sealed";
import { Transport } from "./transport";
import type { Validators } from "../../../../docs/engineering/size.yaml";

type Redacted = ReturnType<typeof v.object<PropertyValidators>>;

// docs/engineering/size.yaml, Validators
/** {@link Validators} */
export class Declared {
  #redacted: Redacted | undefined;
  #transport: GenericValidator | undefined;
  #sealed: SealedArgs | undefined;
  #kinds: Readonly<Record<string, string>> | undefined;
  #args: ValidatorJSON | undefined;
  #returned: GenericValidator | undefined;
  #returns: ValidatorJSON | undefined;

  constructor(
    private readonly fields: PropertyValidators,
    private readonly declaredReturns: PropertyValidators | GenericValidator | undefined,
  ) {}

  get redacted(): Redacted {
    this.#redacted ??= v.object(redactedFields(this.fields));
    return this.#redacted;
  }

  get transport(): GenericValidator {
    this.#transport ??= this.redacted.extend({ [Transport.FIELD]: v.any() });
    return this.#transport;
  }

  get sealed(): SealedArgs {
    this.#sealed ??= new SealedArgs(this.fields);
    return this.#sealed;
  }

  get kinds(): Readonly<Record<string, string>> {
    this.#kinds ??= declaredKinds(this.fields);
    return this.#kinds;
  }

  get args(): ValidatorJSON {
    this.#args ??= encodeValidator(this.redacted);
    return this.#args;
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

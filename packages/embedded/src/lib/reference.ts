import type { FunctionReference, FunctionType, FunctionVisibility } from "convex/server";

import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "./error";
import type { References } from "../../../../docs/spec/runtime/modules.yaml";

type AnyReference = FunctionReference<FunctionType, FunctionVisibility>;

/** {@link References} */
export class Reference {
  static readonly NAME = Symbol.for("functionName");
  static readonly #PATH = Symbol.for("toReferencePath");

  static encode<Ref extends AnyReference>(name: string): Ref;
  static encode(name: string): unknown {
    return { [Reference.NAME]: name };
  }

  static decode(reference: string | object): string {
    if (typeof reference === "string") return reference;
    const read = (): unknown => Reflect.get(reference, Reference.NAME);
    if (read()) {
      const name = read() === undefined ? undefined : read();
      if (typeof name === "string") return name;
    } else {
      const path: unknown = Reflect.get(reference, Reference.#PATH);
      if (typeof path === "string")
        throw new EmbeddedUnsupportedError(`Unsupported component function reference: ${path}`);
    }
    throw new EmbeddedInvalidArgumentError("Expected a Convex function reference.");
  }
}

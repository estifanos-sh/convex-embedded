import type { FunctionReference, FunctionType, FunctionVisibility } from "convex/server";

import { EmbeddedInvalidArgumentError } from "./error";
import type { References } from "../../../../docs/spec/runtime/modules.yaml";

type AnyReference = FunctionReference<FunctionType, FunctionVisibility>;

/** {@link References} */
export class Reference {
  static readonly NAME = Symbol.for("functionName");

  static encode<Ref extends AnyReference>(name: string): Ref;
  static encode(name: string): unknown {
    return { [Reference.NAME]: name };
  }

  static decode(reference: string | object): string {
    if (typeof reference === "string") return reference;
    const name: unknown = Reflect.get(reference, Reference.NAME);
    if (typeof name !== "string")
      throw new EmbeddedInvalidArgumentError("Expected a Convex function reference.");
    return name;
  }
}

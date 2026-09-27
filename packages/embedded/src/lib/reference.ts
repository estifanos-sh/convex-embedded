import type { FunctionReference, FunctionType, FunctionVisibility } from "convex/server";

import { EmbeddedInvalidArgumentError } from "./error";

type AnyReference = FunctionReference<FunctionType, FunctionVisibility>;

/**
 * Convex function references by name, without `convex/server`: a browser bundle then loads only
 * what the app's `convex/browser` client already does. The symbol is the registry one Convex
 * itself reads, so these references are Convex's own.
 */
export class Reference {
  static readonly NAME = Symbol.for("functionName");

  static make<Ref extends AnyReference>(name: string): Ref;
  static make(name: string): unknown {
    return { [Reference.NAME]: name };
  }

  static read(reference: string | object): string {
    if (typeof reference === "string") return reference;
    const name: unknown = Reflect.get(reference, Reference.NAME);
    if (typeof name !== "string")
      throw new EmbeddedInvalidArgumentError("Expected a Convex function reference.");
    return name;
  }
}

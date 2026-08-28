import { v } from "convex/values";
import type { Infer, Validator, ValidatorJSON } from "convex/values";

import {
  type EmbeddedAnnotatedValidator,
  type EmbeddedCrdtValidator,
  withEmbeddedFieldMeta,
} from "./schema/meta";

export type EmbeddedValue<
  Value extends Validator<any, any, any>,
  Placement extends "replicated" | "remote" | "local",
  Collaborative extends boolean = false,
> = EmbeddedAnnotatedValidator<
  Value,
  Placement,
  Collaborative extends true ? EmbeddedCrdtValidator : unknown
>;

function text(): EmbeddedValue<Validator<string>, "replicated", true> {
  return withEmbeddedFieldMeta(v.string(), {
    crdt: { kind: "text" },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<string>, "replicated", true>;
}

function count(): EmbeddedValue<Validator<number>, "replicated", true> {
  return withEmbeddedFieldMeta(v.number(), {
    crdt: { kind: "count" },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<number>, "replicated", true>;
}

/** A structural Loro document whose materialized value is validated by `projection`. */
function loro<T extends Validator<any, "required", any>>(
  projection: T,
): EmbeddedValue<T, "replicated", true> {
  const json = (projection as unknown as { json: ValidatorJSON }).json;
  return withEmbeddedFieldMeta(projection, {
    crdt: { kind: "loro", projection: json },
    placement: "replicated",
  }) as EmbeddedValue<T, "replicated", true>;
}

function set<T extends Validator<any, "required", any>>(
  member: T,
): EmbeddedValue<Validator<Infer<T>[]>, "replicated", true> {
  const json = (member as unknown as { json: ValidatorJSON }).json;
  return withEmbeddedFieldMeta(v.array(member), {
    crdt: { kind: "set", member: json },
    placement: "replicated",
  }) as unknown as EmbeddedValue<Validator<Infer<T>[]>, "replicated", true>;
}

function remote<T extends Validator<any, any, any>>(member: T): EmbeddedValue<T, "remote"> {
  return withEmbeddedFieldMeta(member, { placement: "remote" }) as EmbeddedAnnotatedValidator<
    T,
    "remote"
  >;
}

function local<T extends Validator<any, any, any>>(member: T): EmbeddedValue<T, "local"> {
  return withEmbeddedFieldMeta(member, { placement: "local" }) as EmbeddedAnnotatedValidator<
    T,
    "local"
  >;
}

/** Embedded-aware value constructors and field placement annotations. */
export const e: Readonly<{
  count: typeof count;
  local: typeof local;
  loro: typeof loro;
  remote: typeof remote;
  set: typeof set;
  text: typeof text;
}> = Object.freeze({ count, local, loro, remote, set, text });

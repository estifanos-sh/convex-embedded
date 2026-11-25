import type { GenericId, VBytes, Value } from "convex/values";

import type { Blind } from "../../../../docs/spec/fields/sealed.yaml";

declare const SEALED: unique symbol;

/**
 * A sealed value as every replicated handler sees it, on the device and on the deployment alike:
 * the envelope's bytes, opaque, which a handler stores, copies into a sealed field of the same
 * audience, or returns ({@link Blind}). An Embedded client hands the application its plaintext,
 * `T`, at the call and in each answer.
 *
 * @typeParam T The plaintext's type, as the inner validator of `e.sealed` declares it.
 */
export type Sealed<T> = ArrayBuffer & { readonly [SEALED]: T };

/** The validator `e.sealed` builds: Convex's bytes, typed as the sealed value they hold. */
export type SealedValidator<T> = VBytes<Sealed<T>>;

/** A field or argument as the application passes and reads it: a sealed value's plaintext. */
export type Plain<T> = T extends Sealed<infer Value> ? Value : T;

/**
 * `T` with each sealed value as its plaintext: what an application reads from a replicated
 * function's answer, where the handler itself sees {@link Sealed}. A sealed value sits only at a
 * document's top-level field, so a document's fields are opened one level and never descended
 * into; containers around documents (arrays, a page's object) are. A value typed only as Convex's
 * `Value` holds no typed sealed value, and is kept.
 */
export type Opened<T> = Value extends T
  ? T
  : T extends Sealed<infer Plaintext>
    ? Plaintext
    : T extends Promise<infer Inner>
      ? Promise<Opened<Inner>>
      : T extends { readonly _id: GenericId<string> }
        ? { [Key in keyof T]: Plain<T[Key]> }
        : T extends ArrayBuffer | string | number | bigint | boolean | null | undefined
          ? T
          : T extends object
            ? { [Key in keyof T]: Opened<T[Key]> }
            : T;

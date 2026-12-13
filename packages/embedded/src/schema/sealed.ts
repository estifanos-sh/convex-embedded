import type { GenericId, VBytes, Value } from "convex/values";

import type { Blind, Delivered } from "../../../../docs/spec/fields/sealed.yaml";

declare const SEALED: unique symbol;

/** {@link Blind} */
export type Sealed<T> = ArrayBuffer & { readonly [SEALED]: T };

/** {@link Blind} */
export type SealedValidator<T> = VBytes<Sealed<T>>;

/** {@link Blind} */
export type Plain<T> = T extends Sealed<infer Value> ? Value : T;

/** {@link Delivered} */
export type Unsealed<T> = T extends Sealed<infer Value> ? Value | Sealed<Value> : T;

/** {@link Delivered} */
export type Opened<T> = Value extends T
  ? T
  : T extends Sealed<infer Plaintext>
    ? Plaintext
    : T extends Promise<infer Inner>
      ? Promise<Opened<Inner>>
      : T extends { readonly _id: GenericId<string> }
        ? { [Key in keyof T]: Unsealed<T[Key]> }
        : T extends ArrayBuffer | string | number | bigint | boolean | null | undefined
          ? T
          : T extends object
            ? { [Key in keyof T]: Opened<T[Key]> }
            : T;

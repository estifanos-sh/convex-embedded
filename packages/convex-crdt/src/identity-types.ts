declare const IDENTITY_KEY_BRAND: unique symbol;
declare const IDENTITY_TOKEN_BRAND: unique symbol;

/** Stable equality/UI-key spelling for one binding-owned causal identity. */
export type CausalIdentityKey = string & {
  readonly [IDENTITY_KEY_BRAND]: "CausalIdentityKey";
};

/**
 * A copy-owned, structured-cloneable identity returned by a field binding.
 * The private brand prevents applications from constructing identity authority.
 */
export interface CausalIdentity<Scope, Kind extends string> {
  readonly bytes: ArrayBuffer;
  readonly key: CausalIdentityKey;
  readonly [IDENTITY_TOKEN_BRAND]: readonly [Scope, Kind];
}

export type ContainerKind = "register" | "count" | "set" | "map" | "sequence" | "text" | "tree";

export type GroupId<Scope = unknown> = CausalIdentity<Scope, "group">;
export type OperationId<Scope = unknown> = CausalIdentity<Scope, "operation">;
export type ContainerId<
  Scope = unknown,
  Kind extends ContainerKind = ContainerKind,
> = CausalIdentity<Scope, `container:${Kind}`>;
export type ElementId<Scope = unknown> = CausalIdentity<Scope, "element">;
export type NodeId<Scope = unknown> = CausalIdentity<Scope, "node">;
export type PositionId<
  Scope = unknown,
  Kind extends "sequence" | "tree" = "sequence" | "tree",
> = CausalIdentity<Scope, `position:${Kind}`>;

/** A returned scalar identity. Authoring selectors may provide only its operation and offset. */
export interface ScalarId<Scope = unknown> extends CausalIdentity<Scope, "scalar"> {
  readonly operationId: OperationId<Scope>;
  /** Exact u16 Unicode-scalar offset; this bounded value is intentionally a number. */
  readonly scalarOffset: number;
}

import type { ContainerKind } from "./operation.js";

export type { ContainerKind } from "./operation.js";

/**
 * The readable model: authored operations as the fold reads them, spelled as the scenario corpus
 * spells them. Everything downstream is a pure function of a set of these groups, so two replicas
 * holding the same set agree whatever order they received it in.
 */

export type MergeScalar =
  | { readonly type: "null" }
  | { readonly type: "boolean"; readonly value: boolean }
  | { readonly type: "string"; readonly value: string }
  | { readonly type: "integer"; readonly value: string }
  /**
   * A float as the raw bits it was carried as, in hex.
   *
   * Equality is over the value currency's own bytes, and `+0` and `-0` are one number but two
   * values; the number itself is derived only when a projection renders it.
   */
  | { readonly type: "float"; readonly bits: string }
  | { readonly type: "bytes"; readonly base64: string }
  | { readonly type: "container"; readonly containerId: string; readonly kind: ContainerKind }
  | { readonly type: "array"; readonly items: readonly MergeScalar[] }
  | {
      readonly type: "object";
      readonly entries: readonly { readonly key: string; readonly value: MergeScalar }[];
    };

/** Where inside its owner's value a published container sits. */
export type OwnerPath = readonly ({ readonly key: string } | { readonly index: string })[];

export type MarkAffinity = { readonly start: string; readonly end: string };

type Contribution = { readonly containerId: string };

/**
 * One readable operation. `id` is `actor:counter:ordinal`; every field beyond the discriminant is
 * exactly what `frame.ts` reads off the wire.
 */
export type Operation = { readonly id: string } & (
  | {
      readonly type: "containerCreate";
      readonly kind: ContainerKind;
      readonly owner: { readonly operationId: string; readonly path: OwnerPath };
    }
  | { readonly type: "groupVisibilityAssign"; readonly groupId: string; readonly visible: boolean }
  | (Contribution & { readonly type: "registerAssign"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "setAdd"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "setRetract"; readonly value: MergeScalar })
  | (Contribution & { readonly type: "countAdd"; readonly delta: string })
  | (Contribution & {
      readonly type: "mapAssign";
      readonly key: string;
      readonly value: MergeScalar;
    })
  | (Contribution & { readonly type: "mapRetract"; readonly key: string })
  | (Contribution & {
      readonly type: "sequenceInsert";
      readonly elementId: string;
      readonly afterPositionId: string | null;
      readonly value: MergeScalar;
    })
  | (Contribution & {
      readonly type: "sequenceMove";
      readonly elementId: string;
      readonly afterPositionId: string | null;
    })
  | (Contribution & { readonly type: "sequenceRetract"; readonly elementId: string })
  | (Contribution & {
      readonly type: "textInsert";
      readonly afterScalarId: string | null;
      readonly text: string;
    })
  | (Contribution & { readonly type: "textRetract"; readonly scalarIds: readonly string[] })
  | (Contribution & {
      readonly type: "textMarkAssign";
      readonly scalarIds: readonly string[];
      readonly key: string;
      readonly value: MergeScalar;
      readonly affinity: MarkAffinity;
    })
  | (Contribution & {
      readonly type: "textMarkRetract";
      readonly scalarIds: readonly string[];
      readonly key: string;
      readonly affinity: MarkAffinity;
    })
  | (Contribution & {
      readonly type: "treeInsert";
      readonly nodeId: string;
      readonly parentNodeId: string | null;
      readonly afterPositionId: string | null;
      readonly value: MergeScalar;
    })
  | (Contribution & {
      readonly type: "treeMove";
      readonly nodeId: string;
      readonly parentNodeId: string | null;
      readonly afterPositionId: string | null;
    })
  | (Contribution & { readonly type: "treeRetract"; readonly nodeId: string })
);

export type OperationOf<T extends Operation["type"]> = Extract<Operation, { type: T }>;

export type Group = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
  readonly epoch: string;
  readonly dependencyGroupIds: readonly string[];
  readonly operations: readonly Operation[];
};

export type Container = { readonly id: string; readonly kind: ContainerKind };

export type Scenario = {
  readonly epoch: string;
  readonly containers: readonly Container[];
  readonly groups: readonly Group[];
};

/** `[causalHeight, actor, counter, ordinal]`, compared in that order and height-major. */
export type Priority = readonly [bigint, string, bigint, bigint];

export type Located<O extends Operation = Operation> = {
  readonly group: Group;
  readonly operation: O;
  readonly priority: Priority;
};

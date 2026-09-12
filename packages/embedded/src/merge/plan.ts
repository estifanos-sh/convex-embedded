import type { ContainerKind } from "./operation";
import { base64 } from "../lib/base64";

declare const planBrand: unique symbol;
declare const setRootBrand: unique symbol;
const allPlanSymbols = new WeakSet<object>();

/**
 * A copied causal identity supplied by a prior materialized read or an earlier plan receipt.
 *
 * @remarks Treat this as an opaque capability. `bytes` and `key` must travel together and must
 * never be reconstructed from application data; a plan copies the byte buffer before it is sent
 * to native storage.
 */
export type PlanToken = { readonly bytes: ArrayBuffer; readonly key: string };
/**
 * An opaque result produced while a group plan is being built.
 *
 * @typeParam Kind Semantic role of the symbol within one plan.
 * @remarks It deliberately has no causal bytes or key. It is valid only in the builder that
 * created it or as a leaf in that builder's projected result.
 * @internal
 */
export type PlanSymbol<Kind extends string> = { readonly [planBrand]: Kind };
/**
 * A plan-local container usable directly as both a mutation target and an authored value.
 *
 * @typeParam Kind The container family created by the plan.
 * @remarks The symbol is valid only in its creating plan and resolves to an opaque token in that
 * plan's receipt.
 */
export type PlanContainer<Kind extends ContainerKind> = PlanSymbol<`container:${Kind}`>;
/** @internal */
export type PlanSetRoot<Member> = PlanSymbol<"set-root"> & {
  readonly [setRootBrand]?: (value: Member) => Member;
};
/**
 * A container selected from a previous receipt or created earlier in this plan.
 *
 * @typeParam Kind The container family accepted by the command.
 * @remarks Plan-local containers cannot escape their creating plan; tokens are copied identities
 * returned by earlier materialized reads or receipts.
 */
export type PlanTarget<Kind extends ContainerKind> = PlanContainer<Kind> | PlanToken;
type RootContainer<RootKind extends ContainerKind, RootSetMember> = RootKind extends "set"
  ? PlanSetRoot<RootSetMember>
  : PlanContainer<RootKind>;
/**
 * Selects one scalar produced by a text write.
 *
 * @remarks `scalarOffset` is zero-based and must be less than the write's returned
 * `scalarCount`; native authoring currently limits it to 32,767. The selector is valid only for
 * this plan or a copied token from a prior receipt.
 */
export type PlanScalar = {
  readonly operationId: PlanToken | PlanSymbol<"text-write">;
  readonly scalarOffset: number;
};
/**
 * A text boundary resolved from a stable scalar relation instead of a client-side numeric index.
 *
 * @remarks Scalar-relative anchors preserve their meaning through concurrent inserts and hidden
 * content; use `start` or `end` only for an absolute visible boundary.
 */
export type PlanTextAnchor =
  | { readonly type: "start" | "end" }
  | { readonly type: "before" | "after"; readonly anchor: PlanScalar };
/**
 * A sequence or tree boundary resolved from a stable placement identity.
 *
 * @remarks Tree anchors are valid only under the command's explicit parent. Placement anchors
 * avoid using a materialized index that concurrent moves could invalidate.
 */
export type PlanPlacementAnchor =
  | { readonly type: "start" | "end" }
  | {
      readonly type: "before" | "after";
      readonly anchor: PlanToken | PlanSymbol<"sequence-placement" | "tree-placement">;
    };
/**
 * Values accepted by an authored plan operation.
 *
 * @remarks Array buffers and tokens are copied. Objects must be plain data objects with string
 * keys; functions, class instances, maps, and handles are rejected before the plan reaches
 * storage.
 */
export type PlanValue =
  | null
  | boolean
  | string
  | bigint
  | number
  | ArrayBuffer
  | PlanToken
  | PlanContainer<ContainerKind>
  | readonly PlanValue[]
  | { readonly [key: string]: PlanValue };
/**
 * The restricted plain-data tree returned by a plan callback for receipt resolution.
 *
 * @remarks Functions, Maps, handles, and arbitrary instances are excluded so no user-owned
 * runtime graph has to be traversed or mutated when plan symbols resolve.
 */
export type PlanResult =
  | null
  | boolean
  | string
  | bigint
  | number
  | PlanToken
  | PlanSymbol<string>
  | readonly PlanResult[]
  | { readonly [key: string]: PlanResult };
/**
 * Replaces each plan-local symbol in a callback result with its copied causal identity.
 *
 * @typeParam Value The synchronous plain-data result returned from the planning callback.
 * @remarks This preserves the callback's object and array shape while converting every plan
 * symbol into the durable token that the authoring receipt returned.
 */
export type ResolvePlanResult<Value> =
  Value extends PlanSymbol<string>
    ? PlanToken
    : Value extends readonly (infer Item)[]
      ? readonly ResolvePlanResult<Item>[]
      : Value extends object
        ? { readonly [Key in keyof Value]: ResolvePlanResult<Value[Key]> }
        : Value;

/**
 * The synchronous command builder passed to `field.group.create`.
 *
 * Every mutation names its target explicitly. Commands stage in order and execute atomically as
 * one worker-authored group after the callback returns.
 *
 * @typeParam RootKind The declared root container family for this field.
 * @remarks The callback is synchronous so its command order is deterministic. The completed plan
 * is submitted once, and either every command becomes one authored group or none do.
 */
export interface PlanGroup<
  RootKind extends ContainerKind = ContainerKind,
  RootSetMember = PlanValue,
> {
  /** The declared root container, represented as an ordinary plan target. */
  readonly root: RootContainer<RootKind, RootSetMember>;
  readonly container: {
    /**
     * Creates a plan-local container.
     *
     * @param kind The container kind to create.
     * @returns A target/value symbol resolved only in this group's receipt.
     */
    create<Kind extends ContainerKind>(kind: Kind): PlanContainer<Kind>;
  };
  readonly register: {
    assign(args: { target: PlanTarget<"register">; value: PlanValue }): PlanSymbol<"operation">;
  };
  readonly count: {
    add(args: { target: PlanTarget<"count">; delta: bigint }): PlanSymbol<"operation">;
  };
  readonly set: {
    add(args: {
      target: PlanSetRoot<RootSetMember>;
      value: RootSetMember;
    }): PlanSymbol<"operation">;
    add(args: { target: PlanTarget<"set">; value: PlanValue }): PlanSymbol<"operation">;
    retract(args: {
      target: PlanSetRoot<RootSetMember>;
      value: RootSetMember;
    }): PlanSymbol<"operation">;
    retract(args: { target: PlanTarget<"set">; value: PlanValue }): PlanSymbol<"operation">;
  };
  readonly map: {
    /**
     * Assigns a key on the explicit map target.
     *
     * The assignment is ordered with every other operation in this group and becomes visible only
     * when the whole group is accepted.
     */
    assign(args: {
      target: PlanTarget<"map">;
      key: string;
      value: PlanValue;
    }): PlanSymbol<"operation">;
    /** Removes the value currently associated with `key` on the explicit map target. */
    retract(args: { target: PlanTarget<"map">; key: string }): PlanSymbol<"operation">;
  };
  readonly text: {
    /**
     * Inserts text at an exact relative boundary.
     *
     * @returns A plan-local write whose scalar offsets can be marked or retracted later in the plan.
     */
    insert(args: { target: PlanTarget<"text">; at: PlanTextAnchor; text: string }): {
      /** The plan-local text-write identity used to address inserted scalars. */
      readonly id: PlanSymbol<"text-write">;
      /** Number of selectable scalars written by this insertion. */
      readonly scalarCount: number;
    };
    /** Retracts the explicitly selected scalars from the target text container. */
    retract(args: {
      target: PlanTarget<"text">;
      scalarIds: readonly PlanScalar[];
    }): PlanSymbol<"operation">;
    /**
     * Assigns a mark to selected text scalars.
     *
     * `fixed` keeps an endpoint outside concurrent adjacent insertion; `expand` includes it.
     */
    readonly mark: {
      assign(args: {
        target: PlanTarget<"text">;
        scalarIds: readonly PlanScalar[];
        key: string;
        value: PlanValue;
        affinity: { start: "fixed" | "expand"; end: "fixed" | "expand" };
      }): PlanSymbol<"operation">;
      retract(args: {
        target: PlanTarget<"text">;
        scalarIds: readonly PlanScalar[];
        key: string;
        affinity: { start: "fixed" | "expand"; end: "fixed" | "expand" };
      }): PlanSymbol<"operation">;
    };
  };
  readonly sequence: {
    /** Inserts one sequence element at an exact placement boundary. */
    insert(args: { target: PlanTarget<"sequence">; at: PlanPlacementAnchor; value: PlanValue }): {
      /** The inserted element's plan-local identity. */
      readonly id: PlanSymbol<"sequence-element">;
      /** The stable placement identity that later insertions may anchor to. */
      readonly positionId: PlanSymbol<"sequence-placement">;
    };
    move(args: {
      target: PlanTarget<"sequence">;
      element: PlanToken | PlanSymbol<"sequence-element">;
      at: PlanPlacementAnchor;
    }): {
      /** The moved element's stable identity. */
      readonly id: PlanSymbol<"sequence-element">;
      /** The placement authored by this move for later commands in the same group. */
      readonly positionId: PlanSymbol<"sequence-placement">;
    };
    retract(args: {
      target: PlanTarget<"sequence">;
      element: PlanToken | PlanSymbol<"sequence-element">;
    }): PlanSymbol<"operation">;
  };
  readonly tree: {
    /** Inserts one tree node under an explicit parent at an exact placement boundary. */
    insert(args: {
      target: PlanTarget<"tree">;
      parent: PlanToken | PlanSymbol<"tree-node"> | null;
      at: PlanPlacementAnchor;
      value: PlanValue;
    }): {
      /** The inserted node's plan-local identity. */
      readonly id: PlanSymbol<"tree-node">;
      /** The stable placement identity that later sibling insertions may anchor to. */
      readonly positionId: PlanSymbol<"tree-placement">;
    };
    move(args: {
      target: PlanTarget<"tree">;
      node: PlanToken | PlanSymbol<"tree-node">;
      parent: PlanToken | PlanSymbol<"tree-node"> | null;
      at: PlanPlacementAnchor;
    }): {
      /** The moved node's stable identity. */
      readonly id: PlanSymbol<"tree-node">;
      /** The placement authored by this move for later commands in the same group. */
      readonly positionId: PlanSymbol<"tree-placement">;
    };
    retract(args: {
      target: PlanTarget<"tree">;
      node: PlanToken | PlanSymbol<"tree-node">;
    }): PlanSymbol<"operation">;
  };
}

/** @internal */
type EncodedSymbol = { readonly type: "symbol"; readonly slot: number; readonly kind: string };
/**
 * The one-shot worker request produced by a plan callback.
 *
 * @internal
 */
export type Plan = {
  readonly commands: readonly Record<string, unknown>[];
  readonly result: unknown;
};
/**
 * The worker receipt that resolves a plan callback's projected symbols.
 *
 * @internal
 */
export type PlanExecution = { readonly id: PlanToken; readonly result: unknown };

type SymbolInfo = { kind: string; slot: number };

const copiedToken = (value: PlanToken): PlanToken => {
  if (!(value?.bytes instanceof ArrayBuffer) || typeof value.key !== "string")
    throw new Error("Invalid planned identity");
  return Object.freeze({ bytes: value.bytes.slice(0), key: value.key });
};

const plainRecord = (value: unknown): value is Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
};

/** @internal */
export function createPlanGroup<RootKind extends ContainerKind, RootSetMember = PlanValue>(
  rootKind: RootKind,
): {
  group: PlanGroup<RootKind, RootSetMember>;
  plan<Result extends PlanResult>(result: Result): Plan;
  resolve<Result extends PlanResult>(
    result: Result,
    execution: PlanExecution,
  ): ResolvePlanResult<Result>;
} {
  const symbols = new WeakMap<object, SymbolInfo>();
  const operations: Record<string, unknown>[] = [];
  let nextSlot = 1;
  const symbol = <Kind extends string>(kind: Kind, slot = nextSlot++): PlanSymbol<Kind> => {
    const value = Object.freeze({}) as PlanSymbol<Kind>;
    symbols.set(value, { kind, slot });
    allPlanSymbols.add(value);
    return value;
  };
  const root = symbol(`container:${rootKind}`, 0) as RootContainer<RootKind, RootSetMember>;
  const isPlanSymbol = (value: unknown): value is PlanSymbol<string> =>
    value !== null && typeof value === "object" && symbols.has(value);
  const info = (value: unknown, expected?: string | readonly string[]): SymbolInfo => {
    if (value === null || typeof value !== "object") throw new Error("Plan value is not a symbol");
    const found = symbols.get(value);
    const allowed =
      expected === undefined ? undefined : Array.isArray(expected) ? expected : [expected];
    if (!found || (allowed && !allowed.includes(found.kind)))
      throw new Error("Plan symbol has the wrong kind");
    return found;
  };
  const encodedSymbol = (value: unknown, expected?: string | readonly string[]): EncodedSymbol => {
    const found = info(value, expected);
    return { type: "symbol", slot: found.slot, kind: found.kind };
  };
  const encodedInfo = (value: unknown): SymbolInfo | undefined => {
    if (!plainRecord(value) || value.type !== "symbol") return undefined;
    if (!Number.isSafeInteger(value.slot) || typeof value.kind !== "string")
      throw new Error("Invalid planned symbol");
    return { slot: value.slot as number, kind: value.kind };
  };
  const encodedTarget = (value: unknown, expected: string): EncodedSymbol | PlanToken =>
    isPlanSymbol(value) ? encodedSymbol(value, expected) : copiedToken(value as PlanToken);
  const scalar = (value: PlanScalar): Record<string, unknown> => {
    if (
      !Number.isSafeInteger(value?.scalarOffset) ||
      value.scalarOffset < 0 ||
      value.scalarOffset > 32767
    )
      throw new Error("Invalid planned scalar selector");
    const operationId = isPlanSymbol(value.operationId)
      ? encodedSymbol(value.operationId, "text-write")
      : copiedToken(value.operationId);
    return { operationId, scalarOffset: value.scalarOffset };
  };
  const value = (input: PlanValue): unknown => {
    if (
      input === null ||
      typeof input === "boolean" ||
      typeof input === "string" ||
      typeof input === "bigint" ||
      typeof input === "number"
    )
      return input;
    if (input instanceof ArrayBuffer) return input.slice(0);
    if (isPlanSymbol(input)) {
      const found = info(input);
      if (!found.kind.startsWith("container:")) throw new Error("Plan value is not a container");
      return input;
    }
    if (input !== null && typeof input === "object" && allPlanSymbols.has(input))
      throw new Error("Plan value is not a symbol");
    if (isToken(input)) return copiedToken(input);
    if (Array.isArray(input)) return input.map(value);
    if (!plainRecord(input)) throw new Error("Invalid planned value");
    return Object.fromEntries(
      Object.entries(input).map(([key, item]) => [key, value(item as PlanValue)]),
    );
  };
  const anchor = (
    input: PlanPlacementAnchor,
    kinds: readonly string[],
  ): Record<string, unknown> => {
    if (input?.type === "start" || input?.type === "end") return { type: input.type };
    if (input?.type !== "before" && input?.type !== "after")
      throw new Error("Invalid relative position");
    const relation = isPlanSymbol(input.anchor)
      ? encodedSymbol(input.anchor, kinds)
      : copiedToken(input.anchor);
    return { type: input.type, anchor: relation };
  };
  const textAnchor = (input: PlanTextAnchor): Record<string, unknown> => {
    if (input?.type === "start" || input?.type === "end") return { type: input.type };
    if (input?.type !== "before" && input?.type !== "after")
      throw new Error("Invalid relative position");
    return { type: input.type, anchor: scalar(input.anchor) };
  };
  const operation = (entry: Record<string, unknown>) => {
    const output = symbol("operation");
    operations.push(Object.freeze({ ...entry, output: encodedSymbol(output) }));
    return output;
  };
  const group = Object.freeze({
    root,
    container: Object.freeze({
      create: <Kind extends ContainerKind>(kind: Kind): PlanContainer<Kind> => {
        if (!isContainerKind(kind)) throw new Error("Unsupported planned container kind");
        const created = symbol(`container:${kind}`) as PlanContainer<Kind>;
        operations.push(
          Object.freeze({ op: "container.create", kind, output: encodedSymbol(created) }),
        );
        return created;
      },
    }),
    register: Object.freeze({
      assign: ({
        target,
        value: assigned,
      }: Parameters<PlanGroup<RootKind>["register"]["assign"]>[0]) =>
        operation({
          op: "register.assign",
          target: encodedTarget(target, "container:register"),
          value: value(assigned),
        }),
    }),
    count: Object.freeze({
      add: ({ target, delta }: Parameters<PlanGroup<RootKind>["count"]["add"]>[0]) => {
        if (typeof delta !== "bigint") throw new Error("Count delta must be a bigint");
        return operation({
          op: "count.add",
          target: encodedTarget(target, "container:count"),
          delta,
        });
      },
    }),
    set: Object.freeze({
      add: ({
        target,
        value: added,
      }: {
        target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>;
        value: PlanValue | RootSetMember;
      }) =>
        operation({
          op: "set.add",
          target: encodedTarget(target, "container:set"),
          value: value(added as PlanValue),
        }),
      retract: ({
        target,
        value: removed,
      }: {
        target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>;
        value: PlanValue | RootSetMember;
      }) =>
        operation({
          op: "set.retract",
          target: encodedTarget(target, "container:set"),
          value: value(removed as PlanValue),
        }),
    }),
    map: Object.freeze({
      assign: (args: Parameters<PlanGroup["map"]["assign"]>[0]) => {
        const { target, key, value: assigned } = args;
        if (typeof key !== "string") throw new Error("Map key must be a string");
        return operation({
          op: "map.assign",
          target: encodedTarget(target, "container:map"),
          key,
          value: value(assigned),
        });
      },
      retract: (args: Parameters<PlanGroup["map"]["retract"]>[0]) => {
        const { target, key } = args;
        if (typeof key !== "string") throw new Error("Map key must be a string");
        return operation({
          op: "map.retract",
          target: encodedTarget(target, "container:map"),
          key,
        });
      },
    }),
    text: Object.freeze({
      insert: (args: Parameters<PlanGroup["text"]["insert"]>[0]) => {
        const { target, at, text } = args;
        if (typeof text !== "string" || text.length === 0)
          throw new Error("Text insertion is empty");
        const id = symbol("text-write");
        operations.push(
          Object.freeze({
            op: "text.insert",
            target: encodedTarget(target, "container:text"),
            at: textAnchor(at),
            text,
            output: encodedSymbol(id),
          }),
        );
        return Object.freeze({ id, scalarCount: Array.from(text).length });
      },
      retract: (args: Parameters<PlanGroup["text"]["retract"]>[0]) => {
        const { target, scalarIds } = args;
        return operation({
          op: "text.retract",
          target: encodedTarget(target, "container:text"),
          scalarIds: selectors(scalarIds, scalar),
        });
      },
      mark: Object.freeze({
        assign: ({
          target,
          scalarIds,
          key,
          value: marked,
          affinity,
        }: Parameters<PlanGroup<RootKind>["text"]["mark"]["assign"]>[0]) => {
          if (typeof key !== "string" || !validAffinity(affinity))
            throw new Error("Text marks require a key and explicit boundary affinity");
          return operation({
            op: "text.mark.assign",
            target: encodedTarget(target, "container:text"),
            scalarIds: selectors(scalarIds, scalar),
            key,
            value: value(marked),
            affinity: { ...affinity },
          });
        },
        retract: ({
          target,
          scalarIds,
          key,
          affinity,
        }: Parameters<PlanGroup<RootKind>["text"]["mark"]["retract"]>[0]) => {
          if (typeof key !== "string" || !validAffinity(affinity))
            throw new Error("Text marks require a key and explicit boundary affinity");
          return operation({
            op: "text.mark.retract",
            target: encodedTarget(target, "container:text"),
            scalarIds: selectors(scalarIds, scalar),
            key,
            affinity: { ...affinity },
          });
        },
      }),
    }),
    sequence: Object.freeze({
      insert: (args: Parameters<PlanGroup["sequence"]["insert"]>[0]) => {
        const { target, at, value: inserted } = args;
        const id = symbol("sequence-element");
        const positionId = symbol("sequence-placement", info(id).slot);
        operations.push(
          Object.freeze({
            op: "sequence.insert",
            target: encodedTarget(target, "container:sequence"),
            at: anchor(at, ["sequence-placement"]),
            value: value(inserted),
            output: { id: encodedSymbol(id), positionId: encodedSymbol(positionId) },
          }),
        );
        return Object.freeze({ id, positionId });
      },
      move: ({ target, element, at }: Parameters<PlanGroup<RootKind>["sequence"]["move"]>[0]) => {
        const id = symbol("sequence-element");
        const positionId = symbol("sequence-placement", info(id).slot);
        operations.push(
          Object.freeze({
            op: "sequence.move",
            target: encodedTarget(target, "container:sequence"),
            element: isPlanSymbol(element)
              ? encodedSymbol(element, "sequence-element")
              : copiedToken(element),
            at: anchor(at, ["sequence-placement"]),
            output: { id: encodedSymbol(id), positionId: encodedSymbol(positionId) },
          }),
        );
        return Object.freeze({ id, positionId });
      },
      retract: ({ target, element }: Parameters<PlanGroup<RootKind>["sequence"]["retract"]>[0]) =>
        operation({
          op: "sequence.retract",
          target: encodedTarget(target, "container:sequence"),
          element: isPlanSymbol(element)
            ? encodedSymbol(element, "sequence-element")
            : copiedToken(element),
        }),
    }),
    tree: Object.freeze({
      insert: (args: Parameters<PlanGroup["tree"]["insert"]>[0]) => {
        const { target, parent, at, value: inserted } = args;
        const id = symbol("tree-node");
        const positionId = symbol("tree-placement", info(id).slot);
        operations.push(
          Object.freeze({
            op: "tree.insert",
            target: encodedTarget(target, "container:tree"),
            parent:
              parent === null
                ? null
                : isPlanSymbol(parent)
                  ? encodedSymbol(parent, "tree-node")
                  : copiedToken(parent),
            at: anchor(at, ["tree-placement"]),
            value: value(inserted),
            output: { id: encodedSymbol(id), positionId: encodedSymbol(positionId) },
          }),
        );
        return Object.freeze({ id, positionId });
      },
      move: ({ target, node, parent, at }: Parameters<PlanGroup<RootKind>["tree"]["move"]>[0]) => {
        const id = symbol("tree-node");
        const positionId = symbol("tree-placement", info(id).slot);
        operations.push(
          Object.freeze({
            op: "tree.move",
            target: encodedTarget(target, "container:tree"),
            node: isPlanSymbol(node) ? encodedSymbol(node, "tree-node") : copiedToken(node),
            parent:
              parent === null
                ? null
                : isPlanSymbol(parent)
                  ? encodedSymbol(parent, "tree-node")
                  : copiedToken(parent),
            at: anchor(at, ["tree-placement"]),
            output: { id: encodedSymbol(id), positionId: encodedSymbol(positionId) },
          }),
        );
        return Object.freeze({ id, positionId });
      },
      retract: ({ target, node }: Parameters<PlanGroup<RootKind>["tree"]["retract"]>[0]) =>
        operation({
          op: "tree.retract",
          target: encodedTarget(target, "container:tree"),
          node: isPlanSymbol(node) ? encodedSymbol(node, "tree-node") : copiedToken(node),
        }),
    }),
  });
  const token = (input: PlanToken) => ({
    bytes: Array.from(new Uint8Array(copiedToken(input).bytes)),
    key: input.key,
  });
  const output = (kind: string) => {
    if (kind.startsWith("container:")) return "container";
    if (kind === "text-write" || kind === "operation") return "operation";
    if (kind === "sequence-element") return "element";
    if (kind === "tree-node") return "node";
    if (kind === "sequence-placement" || kind === "tree-placement") return "position";
    throw new Error("Unknown plan symbol output");
  };
  const ref = (input: unknown, scalarOffset?: number): Record<string, unknown> => {
    const found = isPlanSymbol(input) ? info(input) : encodedInfo(input);
    if (found) {
      if (found.slot === 0) throw new Error("The root is not a plan reference");
      return {
        type: "slot",
        slot: found.slot - 1,
        output: scalarOffset === undefined ? output(found.kind) : "scalar",
        ...(scalarOffset === undefined ? {} : { scalarOffset }),
      };
    }
    return { type: "external", token: token(input as PlanToken) };
  };
  const target = (input: unknown): Record<string, unknown> => {
    const found = isPlanSymbol(input) ? info(input) : encodedInfo(input);
    if (found) {
      return found.slot === 0 ? { type: "root" } : { type: "slot", slot: found.slot - 1 };
    }
    return { type: "external", token: token(input as PlanToken) };
  };
  const scalarRef = (input: {
    operationId: unknown;
    scalarOffset: number;
  }): Record<string, unknown> =>
    isPlanSymbol(input.operationId) || encodedInfo(input.operationId) !== undefined
      ? ref(input.operationId, input.scalarOffset)
      : {
          type: "externalScalar",
          selector: {
            operationId: token(input.operationId as PlanToken),
            scalarOffset: input.scalarOffset,
          },
        };
  const authorValue = (input: unknown): Record<string, unknown> => {
    if (input === null) return { type: "null" };
    if (typeof input === "boolean") return { type: "boolean", value: input };
    if (typeof input === "string") return { type: "string", value: input };
    if (typeof input === "bigint") return { type: "integer", value: input.toString() };
    if (typeof input === "number") {
      const bytes = new DataView(new ArrayBuffer(8));
      bytes.setFloat64(0, input);
      return {
        type: "float",
        bits: (Number.isNaN(input) ? 0x7ff8000000000000n : bytes.getBigUint64(0))
          .toString(16)
          .padStart(16, "0"),
      };
    }
    if (input instanceof ArrayBuffer)
      return { type: "bytes", base64: base64(new Uint8Array(input)) };
    const found = isPlanSymbol(input) ? info(input) : encodedInfo(input);
    if (found) {
      if (!found.kind.startsWith("container:")) throw new Error("Plan value is not a container");
      return {
        type: "container",
        kind: found.kind.slice("container:".length),
        ref: ref(input),
      };
    }
    if (Array.isArray(input)) return { type: "array", items: input.map(authorValue) };
    if (!plainRecord(input)) throw new Error("Invalid planned value");
    if ("id" in input && "kind" in input && isToken((input as { id: unknown }).id)) {
      return {
        type: "container",
        kind: input.kind,
        ref: { type: "external", token: token((input as { id: PlanToken }).id) },
      };
    }
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({ key, value: authorValue(value) })),
    };
  };
  const projection = (input: unknown): Record<string, unknown> => {
    if (isPlanSymbol(input)) return ref(input);
    if (input !== null && typeof input === "object" && allPlanSymbols.has(input))
      throw new Error("Plan result contains a foreign symbol");
    if (isToken(input)) return { type: "external", token: token(input) };
    if (input === null || ["boolean", "string", "bigint", "number"].includes(typeof input))
      return authorValue(input);
    if (input instanceof ArrayBuffer) return authorValue(input);
    if (Array.isArray(input)) return { type: "array", items: input.map(projection) };
    if (!plainRecord(input)) throw new Error("Group result must be a plain projected value");
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({ key, value: projection(value) })),
    };
  };
  const command = (entry: Record<string, unknown>): Record<string, unknown> => {
    const { op, output: created, target: addressed, at, value: payload, ...rest } = entry;
    const base = { ...rest } as Record<string, unknown>;
    if (typeof op !== "string") throw new Error("Invalid planned command");
    if (op === "container.create")
      return { type: "containerCreate", slot: ref(created).slot, kind: base.kind };
    const type = op
      .split(".")
      .map((part, index) => (index === 0 ? part : part[0]!.toUpperCase() + part.slice(1)))
      .join("");
    if (addressed !== undefined) base.target = target(addressed);
    if (payload !== undefined) base.value = authorValue(payload);
    if ("delta" in base) base.delta = (base.delta as bigint).toString();
    if (at !== undefined) {
      const anchor = at as { type: string; anchor?: unknown };
      base.anchor =
        anchor.type === "start" || anchor.type === "end"
          ? { type: anchor.type }
          : {
              type: anchor.type,
              ref:
                op === "text.insert"
                  ? scalarRef(anchor.anchor as { operationId: unknown; scalarOffset: number })
                  : ref(anchor.anchor),
            };
    }
    if (created !== undefined) {
      const slot = ref(
        plainRecord(created) && "id" in created ? (created as { id: unknown }).id : created,
      ).slot;
      base.slot = slot;
    }
    if ("scalarIds" in base) {
      base.scalars = (base.scalarIds as Array<{ operationId: unknown; scalarOffset: number }>).map(
        scalarRef,
      );
      delete base.scalarIds;
    }
    if ("element" in base) base.element = ref(base.element);
    if ("node" in base) base.node = ref(base.node);
    if ("parent" in base && base.parent !== null) base.parent = ref(base.parent);
    return { type, ...base };
  };
  const resolve = <Result extends PlanResult>(
    template: Result,
    execution: PlanExecution,
  ): ResolvePlanResult<Result> => {
    const resolved = (expected: PlanResult, actual: unknown): unknown => {
      if (isPlanSymbol(expected)) return copiedToken(actual as PlanToken);
      if (isToken(expected)) {
        const token = copiedToken(actual as PlanToken);
        if (token.key !== expected.key || !sameBytes(token.bytes, expected.bytes))
          throw new Error("Planned result changed a concrete identity");
        return token;
      }
      if (
        expected === null ||
        typeof expected === "boolean" ||
        typeof expected === "string" ||
        typeof expected === "bigint" ||
        typeof expected === "number"
      ) {
        if (!Object.is(expected, actual)) throw new Error("Planned result changed a primitive");
        return expected;
      }
      if (Array.isArray(expected)) {
        if (!Array.isArray(actual) || actual.length !== expected.length)
          throw new Error("Invalid planned result array");
        return Object.freeze(expected.map((item, index) => resolved(item, actual[index])));
      }
      if (!plainRecord(expected) || !plainRecord(actual))
        throw new Error("Invalid planned result object");
      const keys = Object.keys(expected);
      if (keys.length !== Object.keys(actual).length || keys.some((key) => !(key in actual)))
        throw new Error("Invalid planned result object");
      return Object.freeze(
        Object.fromEntries(
          keys.map((key) => [key, resolved(expected[key] as PlanResult, actual[key])]),
        ),
      );
    };
    return resolved(template, execution.result) as ResolvePlanResult<Result>;
  };
  return {
    group: group as PlanGroup<RootKind, RootSetMember>,
    plan: (result) =>
      Object.freeze({
        commands: Object.freeze(operations.map(command)),
        result: projection(result),
      }),
    resolve,
  };
}

function isToken(value: unknown): value is PlanToken {
  return (
    value !== null &&
    typeof value === "object" &&
    "bytes" in value &&
    (value as { bytes?: unknown }).bytes instanceof ArrayBuffer &&
    typeof (value as { key?: unknown }).key === "string"
  );
}

function isContainerKind(value: string): value is ContainerKind {
  return ["register", "count", "set", "map", "sequence", "text", "tree"].includes(value);
}

function selectors<T>(values: readonly T[], encode: (value: T) => Record<string, unknown>) {
  if (!Array.isArray(values) || values.length === 0 || values.length > 4096)
    throw new Error("Invalid planned scalar selection");
  return values.map(encode);
}

function validAffinity(
  value: unknown,
): value is { start: "fixed" | "expand"; end: "fixed" | "expand" } {
  return (
    typeof value === "object" &&
    value !== null &&
    ["fixed", "expand"].includes((value as { start?: unknown }).start as string) &&
    ["fixed", "expand"].includes((value as { end?: unknown }).end as string)
  );
}

function sameBytes(left: ArrayBuffer, right: ArrayBuffer): boolean {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  return a.byteLength === b.byteLength && a.every((value, index) => value === b[index]);
}

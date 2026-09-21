import { containerKind, type ContainerKind } from "./operation";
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
 * The synchronous command builder passed to `field.author`.
 *
 * Every mutation names its target explicitly. Commands stage in order and execute atomically as
 * one worker-authored group after the callback returns. Each container noun is also the call
 * that creates a plan-local container of that kind: `group.text()` creates one, and
 * `group.text.insert(...)` writes into one.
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
  readonly register: (() => PlanContainer<"register">) & {
    assign(args: { target: PlanTarget<"register">; value: PlanValue }): PlanSymbol<"operation">;
  };
  readonly count: (() => PlanContainer<"count">) & {
    add(args: { target: PlanTarget<"count">; delta: bigint }): PlanSymbol<"operation">;
  };
  readonly set: (() => PlanContainer<"set">) & {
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
  readonly map: (() => PlanContainer<"map">) & {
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
  readonly text: (() => PlanContainer<"text">) & {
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
  readonly sequence: (() => PlanContainer<"sequence">) & {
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
  readonly tree: (() => PlanContainer<"tree">) & {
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
export type PlanCommands = {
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

/** The concrete identity a value is, or `undefined`. */
const concrete = (value: unknown): PlanToken | undefined =>
  value !== null &&
  typeof value === "object" &&
  "bytes" in value &&
  "key" in value &&
  value.bytes instanceof ArrayBuffer &&
  typeof value.key === "string"
    ? { bytes: value.bytes, key: value.key }
    : undefined;

const copiedToken = (value: unknown): PlanToken => {
  const token = concrete(value);
  if (token === undefined) throw new Error("Invalid planned identity");
  return Object.freeze({ bytes: token.bytes.slice(0), key: token.key });
};

const plainRecord = (value: unknown): value is Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
};

const wireToken = (input: unknown) => {
  const copied = copiedToken(input);
  return { bytes: Array.from(new Uint8Array(copied.bytes)), key: copied.key };
};

const outputKind = (kind: string) => {
  if (kind.startsWith("container:")) return "container";
  if (kind === "text-write" || kind === "operation") return "operation";
  if (kind === "sequence-element") return "element";
  if (kind === "tree-node") return "node";
  if (kind === "sequence-placement" || kind === "tree-placement") return "position";
  throw new Error("Unknown plan symbol output");
};

const encodedInfo = (value: unknown): SymbolInfo | undefined => {
  if (!plainRecord(value) || value.type !== "symbol") return undefined;
  const { slot, kind } = value;
  if (typeof slot !== "number" || !Number.isSafeInteger(slot) || typeof kind !== "string")
    throw new Error("Invalid planned symbol");
  return { slot, kind };
};

/**
 * One group's plan: the builder the callback authors through, the commands it staged, and the
 * receipt resolution that turns its projected symbols into copied identities.
 *
 * @internal
 */
export class Plan<RootKind extends ContainerKind, RootSetMember = PlanValue> {
  readonly group: PlanGroup<RootKind, RootSetMember>;
  private readonly symbols = new WeakMap<object, SymbolInfo>();
  private readonly operations: Record<string, unknown>[] = [];
  private nextSlot = 1;

  constructor(rootKind: RootKind) {
    // Plan symbols carry their kind only as a phantom type; the casts on symbols, the root, and
    // the group are where the builder's runtime table becomes those types.
    const root = this.symbol(`container:${rootKind}`, 0) as RootContainer<RootKind, RootSetMember>;
    const group = {
      root,
      register: Object.assign(() => this.create("register"), {
        assign: ({
          target,
          value: assigned,
        }: Parameters<PlanGroup<RootKind>["register"]["assign"]>[0]) =>
          this.operation({
            op: "register.assign",
            target: this.identity(target, "container:register"),
            value: this.value(assigned),
          }),
      }),
      count: Object.assign(() => this.create("count"), {
        add: ({ target, delta }: Parameters<PlanGroup<RootKind>["count"]["add"]>[0]) => {
          if (typeof delta !== "bigint") throw new Error("Count delta must be a bigint");
          return this.operation({
            op: "count.add",
            target: this.identity(target, "container:count"),
            delta,
          });
        },
      }),
      set: Object.assign(() => this.create("set"), {
        add: ({
          target,
          value: added,
        }: {
          target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>;
          value: PlanValue | RootSetMember;
        }) =>
          this.operation({
            op: "set.add",
            target: this.identity(target, "container:set"),
            value: this.value(added),
          }),
        retract: ({
          target,
          value: removed,
        }: {
          target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>;
          value: PlanValue | RootSetMember;
        }) =>
          this.operation({
            op: "set.retract",
            target: this.identity(target, "container:set"),
            value: this.value(removed),
          }),
      }),
      map: Object.assign(() => this.create("map"), {
        assign: (args: Parameters<PlanGroup["map"]["assign"]>[0]) => {
          const { target, key, value: assigned } = args;
          if (typeof key !== "string") throw new Error("Map key must be a string");
          return this.operation({
            op: "map.assign",
            target: this.identity(target, "container:map"),
            key,
            value: this.value(assigned),
          });
        },
        retract: (args: Parameters<PlanGroup["map"]["retract"]>[0]) => {
          const { target, key } = args;
          if (typeof key !== "string") throw new Error("Map key must be a string");
          return this.operation({
            op: "map.retract",
            target: this.identity(target, "container:map"),
            key,
          });
        },
      }),
      text: Object.assign(() => this.create("text"), {
        insert: (args: Parameters<PlanGroup["text"]["insert"]>[0]) => {
          const { target, at, text } = args;
          if (typeof text !== "string" || text.length === 0)
            throw new Error("Text insertion is empty");
          const id = this.symbol("text-write");
          this.operations.push(
            Object.freeze({
              op: "text.insert",
              target: this.identity(target, "container:text"),
              at: this.textAnchor(at),
              text,
              output: this.encodedSymbol(id),
            }),
          );
          return Object.freeze({ id, scalarCount: Array.from(text).length });
        },
        retract: (args: Parameters<PlanGroup["text"]["retract"]>[0]) => {
          const { target, scalarIds } = args;
          return this.operation({
            op: "text.retract",
            target: this.identity(target, "container:text"),
            scalarIds: selectors(scalarIds, this.scalar),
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
            const bounds = markAffinity(affinity);
            if (typeof key !== "string" || bounds === undefined)
              throw new Error("Text marks require a key and explicit boundary affinity");
            return this.operation({
              op: "text.mark.assign",
              target: this.identity(target, "container:text"),
              scalarIds: selectors(scalarIds, this.scalar),
              key,
              value: this.value(marked),
              affinity: bounds,
            });
          },
          retract: ({
            target,
            scalarIds,
            key,
            affinity,
          }: Parameters<PlanGroup<RootKind>["text"]["mark"]["retract"]>[0]) => {
            const bounds = markAffinity(affinity);
            if (typeof key !== "string" || bounds === undefined)
              throw new Error("Text marks require a key and explicit boundary affinity");
            return this.operation({
              op: "text.mark.retract",
              target: this.identity(target, "container:text"),
              scalarIds: selectors(scalarIds, this.scalar),
              key,
              affinity: bounds,
            });
          },
        }),
      }),
      sequence: Object.assign(() => this.create("sequence"), {
        insert: (args: Parameters<PlanGroup["sequence"]["insert"]>[0]) => {
          const { target, at, value: inserted } = args;
          return this.placed("sequence.insert", "sequence-element", "sequence-placement", {
            target: this.identity(target, "container:sequence"),
            at: this.anchor(at, ["sequence-placement"]),
            value: this.value(inserted),
          });
        },
        move: ({ target, element, at }: Parameters<PlanGroup<RootKind>["sequence"]["move"]>[0]) =>
          this.placed("sequence.move", "sequence-element", "sequence-placement", {
            target: this.identity(target, "container:sequence"),
            element: this.identity(element, "sequence-element"),
            at: this.anchor(at, ["sequence-placement"]),
          }),
        retract: ({ target, element }: Parameters<PlanGroup<RootKind>["sequence"]["retract"]>[0]) =>
          this.operation({
            op: "sequence.retract",
            target: this.identity(target, "container:sequence"),
            element: this.identity(element, "sequence-element"),
          }),
      }),
      tree: Object.assign(() => this.create("tree"), {
        insert: (args: Parameters<PlanGroup["tree"]["insert"]>[0]) => {
          const { target, parent, at, value: inserted } = args;
          return this.placed("tree.insert", "tree-node", "tree-placement", {
            target: this.identity(target, "container:tree"),
            parent: parent === null ? null : this.identity(parent, "tree-node"),
            at: this.anchor(at, ["tree-placement"]),
            value: this.value(inserted),
          });
        },
        move: ({ target, node, parent, at }: Parameters<PlanGroup<RootKind>["tree"]["move"]>[0]) =>
          this.placed("tree.move", "tree-node", "tree-placement", {
            target: this.identity(target, "container:tree"),
            node: this.identity(node, "tree-node"),
            parent: parent === null ? null : this.identity(parent, "tree-node"),
            at: this.anchor(at, ["tree-placement"]),
          }),
        retract: ({ target, node }: Parameters<PlanGroup<RootKind>["tree"]["retract"]>[0]) =>
          this.operation({
            op: "tree.retract",
            target: this.identity(target, "container:tree"),
            node: this.identity(node, "tree-node"),
          }),
      }),
    };
    for (const noun of Object.values(group)) Object.freeze(noun);
    this.group = Object.freeze(group);
  }

  /** The staged commands and projected result, as the worker executes them. */
  commands<Result extends PlanResult>(result: Result): PlanCommands {
    return Object.freeze({
      commands: Object.freeze(this.operations.map((entry) => this.command(entry))),
      result: this.projection(result),
    });
  }

  resolve<Result extends PlanResult>(
    template: Result,
    execution: PlanExecution,
  ): ResolvePlanResult<Result> {
    const resolved = (expected: unknown, actual: unknown): unknown => {
      if (this.planned(expected)) return copiedToken(actual);
      const expectedToken = concrete(expected);
      if (expectedToken) {
        const token = copiedToken(actual);
        if (token.key !== expectedToken.key || !sameBytes(token.bytes, expectedToken.bytes))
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
        Object.fromEntries(keys.map((key) => [key, resolved(expected[key], actual[key])])),
      );
    };
    return resolved(template, execution.result) as ResolvePlanResult<Result>;
  }

  private symbol<Kind extends string>(kind: Kind, slot = this.nextSlot++): PlanSymbol<Kind> {
    const value = Object.freeze({}) as PlanSymbol<Kind>;
    this.symbols.set(value, { kind, slot });
    allPlanSymbols.add(value);
    return value;
  }

  private create<Kind extends ContainerKind>(kind: Kind): PlanContainer<Kind> {
    if (containerKind(kind) === undefined) throw new Error("Unsupported planned container kind");
    const created = this.symbol(`container:${kind}`) as PlanContainer<Kind>;
    this.operations.push(
      Object.freeze({ op: "container.create", kind, output: this.encodedSymbol(created) }),
    );
    return created;
  }

  /** What a value plans, or `undefined` for anything that is not one of this group's symbols. */
  private planned(value: unknown): SymbolInfo | undefined {
    return value !== null && typeof value === "object" ? this.symbols.get(value) : undefined;
  }

  private info(value: unknown, expected?: string | readonly string[]): SymbolInfo {
    if (value === null || typeof value !== "object") throw new Error("Plan value is not a symbol");
    const found = this.symbols.get(value);
    const allowed =
      expected === undefined ? undefined : Array.isArray(expected) ? expected : [expected];
    if (!found || (allowed && !allowed.includes(found.kind)))
      throw new Error("Plan symbol has the wrong kind");
    return found;
  }

  private encodedSymbol(value: unknown, expected?: string | readonly string[]): EncodedSymbol {
    const found = this.info(value, expected);
    return { type: "symbol", slot: found.slot, kind: found.kind };
  }

  private identity(
    value: unknown,
    expected: string | readonly string[],
  ): EncodedSymbol | PlanToken {
    return this.planned(value) ? this.encodedSymbol(value, expected) : copiedToken(value);
  }

  private readonly scalar = (value: PlanScalar): Record<string, unknown> => {
    if (
      !Number.isSafeInteger(value?.scalarOffset) ||
      value.scalarOffset < 0 ||
      value.scalarOffset > 32767
    )
      throw new Error("Invalid planned scalar selector");
    return {
      operationId: this.identity(value.operationId, "text-write"),
      scalarOffset: value.scalarOffset,
    };
  };

  private value(input: unknown): unknown {
    if (
      input === null ||
      typeof input === "boolean" ||
      typeof input === "string" ||
      typeof input === "bigint" ||
      typeof input === "number"
    )
      return input;
    if (input instanceof ArrayBuffer) return input.slice(0);
    const found = this.planned(input);
    if (found) {
      if (!found.kind.startsWith("container:")) throw new Error("Plan value is not a container");
      return input;
    }
    if (input !== null && typeof input === "object" && allPlanSymbols.has(input))
      throw new Error("Plan value is not a symbol");
    if (concrete(input)) return copiedToken(input);
    if (Array.isArray(input)) return input.map((item) => this.value(item));
    if (!plainRecord(input)) throw new Error("Invalid planned value");
    return Object.fromEntries(Object.entries(input).map(([key, item]) => [key, this.value(item)]));
  }

  private anchor(input: PlanPlacementAnchor, kinds: readonly string[]): Record<string, unknown> {
    if (input?.type === "start" || input?.type === "end") return { type: input.type };
    if (input?.type !== "before" && input?.type !== "after")
      throw new Error("Invalid relative position");
    return { type: input.type, anchor: this.identity(input.anchor, kinds) };
  }

  private textAnchor(input: PlanTextAnchor): Record<string, unknown> {
    if (input?.type === "start" || input?.type === "end") return { type: input.type };
    if (input?.type !== "before" && input?.type !== "after")
      throw new Error("Invalid relative position");
    return { type: input.type, anchor: this.scalar(input.anchor) };
  }

  private operation(entry: Record<string, unknown>): PlanSymbol<"operation"> {
    const output = this.symbol("operation");
    this.operations.push(Object.freeze({ ...entry, output: this.encodedSymbol(output) }));
    return output;
  }

  /** An insert or move: one element or node identity and the placement it now holds. */
  private placed<Id extends string, PositionId extends string>(
    op: string,
    idKind: Id,
    positionKind: PositionId,
    entry: Record<string, unknown>,
  ): { readonly id: PlanSymbol<Id>; readonly positionId: PlanSymbol<PositionId> } {
    const id = this.symbol(idKind);
    const positionId = this.symbol(positionKind, this.info(id).slot);
    this.operations.push(
      Object.freeze({
        op,
        ...entry,
        output: { id: this.encodedSymbol(id), positionId: this.encodedSymbol(positionId) },
      }),
    );
    return Object.freeze({ id, positionId });
  }

  private ref(input: unknown, scalarOffset?: number): Record<string, unknown> {
    const found = this.planned(input) ?? encodedInfo(input);
    if (found) {
      if (found.slot === 0) throw new Error("The root is not a plan reference");
      return {
        type: "slot",
        slot: found.slot - 1,
        output: scalarOffset === undefined ? outputKind(found.kind) : "scalar",
        ...(scalarOffset === undefined ? {} : { scalarOffset }),
      };
    }
    return { type: "external", token: wireToken(input) };
  }

  private target(input: unknown): Record<string, unknown> {
    const found = this.planned(input) ?? encodedInfo(input);
    if (found) {
      return found.slot === 0 ? { type: "root" } : { type: "slot", slot: found.slot - 1 };
    }
    return { type: "external", token: wireToken(input) };
  }

  private scalarRef(input: unknown): Record<string, unknown> {
    if (!plainRecord(input) || typeof input.scalarOffset !== "number")
      throw new Error("Invalid planned scalar selector");
    const { operationId, scalarOffset } = input;
    return (this.planned(operationId) ?? encodedInfo(operationId)) !== undefined
      ? this.ref(operationId, scalarOffset)
      : { type: "externalScalar", selector: { operationId: wireToken(operationId), scalarOffset } };
  }

  private authorValue(input: unknown): Record<string, unknown> {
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
    const found = this.planned(input) ?? encodedInfo(input);
    if (found) {
      if (!found.kind.startsWith("container:")) throw new Error("Plan value is not a container");
      return {
        type: "container",
        kind: found.kind.slice("container:".length),
        ref: this.ref(input),
      };
    }
    if (Array.isArray(input))
      return { type: "array", items: input.map((item) => this.authorValue(item)) };
    if (!plainRecord(input)) throw new Error("Invalid planned value");
    if ("id" in input && "kind" in input && concrete(input.id) !== undefined) {
      return {
        type: "container",
        kind: input.kind,
        ref: { type: "external", token: wireToken(input.id) },
      };
    }
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({
        key,
        value: this.authorValue(value),
      })),
    };
  }

  private projection(input: unknown): Record<string, unknown> {
    if (this.planned(input)) return this.ref(input);
    if (input !== null && typeof input === "object" && allPlanSymbols.has(input))
      throw new Error("Plan result contains a foreign symbol");
    const external = concrete(input);
    if (external) return { type: "external", token: wireToken(external) };
    if (input === null || ["boolean", "string", "bigint", "number"].includes(typeof input))
      return this.authorValue(input);
    if (input instanceof ArrayBuffer) return this.authorValue(input);
    if (Array.isArray(input))
      return { type: "array", items: input.map((item) => this.projection(item)) };
    if (!plainRecord(input)) throw new Error("Group result must be a plain projected value");
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({
        key,
        value: this.projection(value),
      })),
    };
  }

  private command(entry: Record<string, unknown>): Record<string, unknown> {
    const { op, output: created, target: addressed, at, value: payload, ...rest } = entry;
    const base: Record<string, unknown> = { ...rest };
    if (typeof op !== "string") throw new Error("Invalid planned command");
    if (op === "container.create")
      return { type: "containerCreate", slot: this.ref(created).slot, kind: base.kind };
    const type = op
      .split(".")
      .map((part, index) => (index === 0 ? part : part.charAt(0).toUpperCase() + part.slice(1)))
      .join("");
    if (addressed !== undefined) base.target = this.target(addressed);
    if (payload !== undefined) base.value = this.authorValue(payload);
    if (typeof base.delta === "bigint") base.delta = base.delta.toString();
    if (at !== undefined) {
      if (!plainRecord(at) || typeof at.type !== "string")
        throw new Error("Invalid planned anchor");
      base.anchor =
        at.type === "start" || at.type === "end"
          ? { type: at.type }
          : {
              type: at.type,
              ref: op === "text.insert" ? this.scalarRef(at.anchor) : this.ref(at.anchor),
            };
    }
    if (created !== undefined) {
      base.slot = this.ref(plainRecord(created) && "id" in created ? created.id : created).slot;
    }
    if (Array.isArray(base.scalarIds)) {
      base.scalars = base.scalarIds.map((scalar) => this.scalarRef(scalar));
      delete base.scalarIds;
    }
    if ("element" in base) base.element = this.ref(base.element);
    if ("node" in base) base.node = this.ref(base.node);
    if ("parent" in base && base.parent !== null) base.parent = this.ref(base.parent);
    return { type, ...base };
  }
}

function selectors<T>(values: readonly T[], encode: (value: T) => Record<string, unknown>) {
  if (!Array.isArray(values) || values.length === 0 || values.length > 4096)
    throw new Error("Invalid planned scalar selection");
  return values.map(encode);
}

type Boundary = "fixed" | "expand";
const boundary = (value: unknown): Boundary | undefined =>
  value === "fixed" || value === "expand" ? value : undefined;
/** The mark's boundary affinity as declared, or `undefined` when either side is missing. */
function markAffinity(value: unknown): { start: Boundary; end: Boundary } | undefined {
  if (typeof value !== "object" || value === null || !("start" in value && "end" in value))
    return undefined;
  const start = boundary(value.start);
  const end = boundary(value.end);
  return start === undefined || end === undefined ? undefined : { start, end };
}

function sameBytes(left: ArrayBuffer, right: ArrayBuffer): boolean {
  const a = new Uint8Array(left);
  const b = new Uint8Array(right);
  return a.byteLength === b.byteLength && a.every((value, index) => value === b[index]);
}

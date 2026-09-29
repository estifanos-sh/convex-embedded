import type { Observation, PointObservation, RangeObservation } from "./binding";
import { type ContainerKind } from "./operation";
import { base64 } from "../lib/base64";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";

/** The commands one plan holds, as the device store's `AUTHOR_PLAN_MAX_COMMANDS` bounds it. */
const PLAN_COMMANDS = 256;

declare const planBrand: unique symbol;
declare const setRootBrand: unique symbol;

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
export class PlanSymbol<Kind extends string> {
  declare readonly [planBrand]: Kind;
  constructor(
    readonly plan: object,
    readonly kind: Kind,
    readonly slot: number,
  ) {
    Object.freeze(this);
  }
}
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
 * `count` consecutive scalars of one text write, starting at `scalarOffset`.
 *
 * @remarks The runs a read hands out (`TextRun.scalars`, a change's `removed`) are runs in this
 * sense, so a selection can be retracted or marked as the runs it was read as. One operation may
 * cover at most 4,096 runs and 32,768 scalars.
 */
export type PlanScalarRun = PlanScalar & { readonly count: number };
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

type Affinity = { start: "fixed" | "expand"; end: "fixed" | "expand" };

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
  /**
   * Admits the group only while the observed slot is still held by the observed contribution, or
   * still held by none. A value retracted and assigned again is a different contribution, so the
   * requirement does not hold for it; an edit to any other slot leaves it holding.
   */
  require(observation: PointObservation<unknown>, holds: "operation"): void;
  /**
   * Admits the group only while exactly the observed members, in order, sit between the range's
   * two gaps: nothing inserted between them, and none retracted, moved, or reordered.
   */
  require(observation: RangeObservation<unknown>, holds: "members"): void;
  readonly cell: (() => PlanContainer<"cell">) & {
    /**
     * Assigns the explicit cell target. With `basis`, the assignment resolves the conflict that
     * basis was read from, and the group is refused unless the cell's maximal contributions are
     * still exactly the ones it names.
     */
    assign(args: {
      target: PlanTarget<"cell">;
      value: PlanValue;
      basis?: string;
    }): PlanSymbol<"operation">;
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
     * when the whole group is accepted. With `basis`, it resolves the key's conflict that basis was
     * read from, and the group is refused unless the key's maximal contributions are still
     * exactly the ones it names.
     */
    assign(args: {
      target: PlanTarget<"map">;
      key: string;
      value: PlanValue;
      basis?: string;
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
    /** Retracts the selected scalar runs from the target text container. */
    retract(args: {
      target: PlanTarget<"text">;
      scalars: readonly PlanScalarRun[];
    }): PlanSymbol<"operation">;
    /**
     * Assigns a mark to selected text scalars.
     *
     * `fixed` keeps an endpoint outside concurrent adjacent insertion; `expand` includes it.
     */
    readonly mark: {
      /**
       * With `basis`, the assignment resolves the mark conflict that basis was read from, and the
       * group is refused unless every scalar it names still has exactly that maximal set.
       */
      assign(args: {
        target: PlanTarget<"text">;
        scalars: readonly PlanScalarRun[];
        key: string;
        value: PlanValue;
        affinity: Affinity;
        basis?: string;
      }): PlanSymbol<"operation">;
      retract(args: {
        target: PlanTarget<"text">;
        scalars: readonly PlanScalarRun[];
        key: string;
        affinity: Affinity;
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

/**
 * The one-shot worker request produced by a plan callback.
 *
 * @internal
 */
export type PlanCommands = {
  readonly commands: readonly Record<string, unknown>[];
  readonly result: unknown;
  /** A visibility plan's one assignment, which authors a group of its own beside no command. */
  readonly visibility?: { readonly target: unknown; readonly visible: boolean };
};
/**
 * The worker receipt that resolves a plan callback's projected symbols.
 *
 * @internal
 */
export type PlanExecution = { readonly id: PlanToken; readonly result: unknown };

type Wire = Record<string, unknown>;
type Args<Method> = Method extends (args: infer A) => unknown ? A : never;

const ROOT = -1;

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
  if (token === undefined) throw new EmbeddedInvalidArgumentError("Invalid planned identity");
  return Object.freeze({ bytes: token.bytes.slice(0), key: token.key });
};

const plainRecord = (value: unknown): value is Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
};

const external = (input: unknown): Wire => {
  const copied = copiedToken(input);
  return {
    type: "external",
    token: { bytes: Array.from(new Uint8Array(copied.bytes)), key: copied.key },
  };
};

const basis = (input: unknown): { basis?: string } => {
  if (input === undefined) return {};
  if (typeof input !== "string" || input.length === 0)
    throw new EmbeddedInvalidArgumentError("A basis is a read's sealed basis");
  return { basis: input };
};

/** The token a requirement names as evidence, or `null` when the slot was observed empty. */
const evidence = (identity: unknown) => (identity === null ? null : external(identity).token);

const output = (kind: string): string => {
  if (kind.startsWith("container:")) return "container";
  if (kind === "text-write" || kind === "operation") return "operation";
  if (kind === "sequence-element") return "element";
  if (kind === "tree-node") return "node";
  return "position";
};

const primitive = (input: unknown): Wire | undefined => {
  if (input === null) return { type: "null" };
  if (typeof input === "boolean" || typeof input === "string")
    return { type: typeof input, value: input };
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
  if (input instanceof ArrayBuffer) return { type: "bytes", base64: base64(new Uint8Array(input)) };
  return undefined;
};

const boundary = (value: unknown): "fixed" | "expand" =>
  value === "fixed" || value === "expand"
    ? value
    : (() => {
        throw new EmbeddedInvalidArgumentError(
          "Text marks require a key and explicit boundary affinity",
        );
      })();

/**
 * One group's plan: the builder the callback authors through, the wire commands it staged, and
 * the receipt resolution that turns its projected symbols into copied identities.
 *
 * @internal
 */
export class Plan<RootKind extends ContainerKind, RootSetMember = PlanValue> {
  readonly group: PlanGroup<RootKind, RootSetMember>;
  readonly #commands: Wire[] = [];
  readonly #root: PlanSymbol<string>;
  /** Each slot's ordinal among the group's operations; a requirement is none. */
  readonly #ordinals: (number | undefined)[] = [];
  #operations = 0;
  #visibility = false;

  constructor(readonly rootKind: ContainerKind) {
    // Plan symbols carry their kind only as a phantom type; the casts on the root and the group
    // are where the builder's runtime table becomes those types.
    this.#root = new PlanSymbol(this, `container:${rootKind}`, ROOT);
    const root = this.#root as RootContainer<RootKind, RootSetMember>;
    const create = <Kind extends ContainerKind>(kind: Kind): PlanContainer<Kind> =>
      new PlanSymbol(this, `container:${kind}`, this.#push({ type: "containerCreate", kind }));
    const text = (args: Args<PlanGroup["text"]["insert"]>) => {
      if (typeof args.text !== "string" || args.text.length === 0)
        throw new EmbeddedInvalidArgumentError("Text insertion is empty");
      const slot = this.#push({
        type: "textInsert",
        target: this.#target(args.target, "container:text"),
        anchor: this.#anchor(args.at, (anchor) => this.#scalar(anchor)),
        text: args.text,
      });
      return Object.freeze({
        id: new PlanSymbol(this, "text-write", slot),
        scalarCount: Array.from(args.text).length,
      });
    };
    const group = {
      root,
      require: (observation: Observation<unknown>, holds: "operation" | "members") => {
        const ranged = observation.kind === "sequenceRange" || observation.kind === "textRange";
        if (holds !== (ranged ? "members" : "operation"))
          throw new EmbeddedInvalidArgumentError(
            "A range requirement holds by members; any other holds by operation",
          );
        this.#push(this.#requirement(observation), false);
      },
      cell: Object.assign(() => create("cell"), {
        assign: (args: Args<PlanGroup["cell"]["assign"]>) =>
          this.#operation({
            type: "cellAssign",
            target: this.#target(args.target, "container:cell"),
            value: this.#value(args.value),
            ...basis(args.basis),
          }),
      }),
      count: Object.assign(() => create("count"), {
        add: (args: Args<PlanGroup["count"]["add"]>) => {
          if (typeof args.delta !== "bigint")
            throw new EmbeddedInvalidArgumentError("Count delta must be a bigint");
          return this.#operation({
            type: "countAdd",
            target: this.#target(args.target, "container:count"),
            delta: args.delta.toString(),
          });
        },
      }),
      set: Object.assign(() => create("set"), {
        add: (args: { target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>; value: unknown }) =>
          this.#operation({
            type: "setAdd",
            target: this.#target(args.target, "container:set"),
            value: this.#value(args.value),
          }),
        retract: (args: {
          target: PlanTarget<"set"> | PlanSetRoot<RootSetMember>;
          value: unknown;
        }) =>
          this.#operation({
            type: "setRetract",
            target: this.#target(args.target, "container:set"),
            value: this.#value(args.value),
          }),
      }),
      map: Object.assign(() => create("map"), {
        assign: (args: Args<PlanGroup["map"]["assign"]>) =>
          this.#operation({
            type: "mapAssign",
            target: this.#target(args.target, "container:map"),
            key: this.#key(args.key),
            value: this.#value(args.value),
            ...basis(args.basis),
          }),
        retract: (args: Args<PlanGroup["map"]["retract"]>) =>
          this.#operation({
            type: "mapRetract",
            target: this.#target(args.target, "container:map"),
            key: this.#key(args.key),
          }),
      }),
      text: Object.assign(() => create("text"), {
        insert: text,
        retract: (args: Args<PlanGroup["text"]["retract"]>) =>
          this.#operation({
            type: "textRetract",
            target: this.#target(args.target, "container:text"),
            scalars: this.#scalars(args.scalars),
          }),
        mark: Object.freeze({
          assign: (args: Args<PlanGroup["text"]["mark"]["assign"]>) =>
            this.#operation({
              type: "textMarkAssign",
              target: this.#target(args.target, "container:text"),
              scalars: this.#scalars(args.scalars),
              key: this.#key(args.key),
              value: this.#value(args.value),
              affinity: this.#affinity(args.affinity),
              ...basis(args.basis),
            }),
          retract: (args: Args<PlanGroup["text"]["mark"]["retract"]>) =>
            this.#operation({
              type: "textMarkRetract",
              target: this.#target(args.target, "container:text"),
              scalars: this.#scalars(args.scalars),
              key: this.#key(args.key),
              affinity: this.#affinity(args.affinity),
            }),
        }),
      }),
      sequence: Object.assign(() => create("sequence"), {
        insert: (args: Args<PlanGroup["sequence"]["insert"]>) =>
          this.#placed("sequence-element", "sequence-placement", {
            type: "sequenceInsert",
            target: this.#target(args.target, "container:sequence"),
            anchor: this.#anchor(args.at, (anchor) => this.#ref(anchor, "sequence-placement")),
            value: this.#value(args.value),
          }),
        move: (args: Args<PlanGroup["sequence"]["move"]>) =>
          this.#placed("sequence-element", "sequence-placement", {
            type: "sequenceMove",
            target: this.#target(args.target, "container:sequence"),
            element: this.#ref(args.element, "sequence-element"),
            anchor: this.#anchor(args.at, (anchor) => this.#ref(anchor, "sequence-placement")),
          }),
        retract: (args: Args<PlanGroup["sequence"]["retract"]>) =>
          this.#operation({
            type: "sequenceRetract",
            target: this.#target(args.target, "container:sequence"),
            element: this.#ref(args.element, "sequence-element"),
          }),
      }),
      tree: Object.assign(() => create("tree"), {
        insert: (args: Args<PlanGroup["tree"]["insert"]>) =>
          this.#placed("tree-node", "tree-placement", {
            type: "treeInsert",
            target: this.#target(args.target, "container:tree"),
            parent: args.parent === null ? null : this.#ref(args.parent, "tree-node"),
            anchor: this.#anchor(args.at, (anchor) => this.#ref(anchor, "tree-placement")),
            value: this.#value(args.value),
          }),
        move: (args: Args<PlanGroup["tree"]["move"]>) =>
          this.#placed("tree-node", "tree-placement", {
            type: "treeMove",
            target: this.#target(args.target, "container:tree"),
            node: this.#ref(args.node, "tree-node"),
            parent: args.parent === null ? null : this.#ref(args.parent, "tree-node"),
            anchor: this.#anchor(args.at, (anchor) => this.#ref(anchor, "tree-placement")),
          }),
        retract: (args: Args<PlanGroup["tree"]["retract"]>) =>
          this.#operation({
            type: "treeRetract",
            target: this.#target(args.target, "container:tree"),
            node: this.#ref(args.node, "tree-node"),
          }),
      }),
    };
    for (const noun of Object.values(group)) Object.freeze(noun);
    this.group = Object.freeze(group);
  }

  /** Whether nothing is staged: a plan without commands authors no group. */
  get empty(): boolean {
    return this.#commands.length === 0;
  }

  /** The root as a target of `kind`, which must be the root's own. */
  root<Kind extends ContainerKind>(kind: Kind): PlanContainer<Kind> {
    if (kind !== this.rootKind)
      throw new EmbeddedInvalidArgumentError(`The root is a ${this.rootKind}, not a ${kind}`);
    // Checked against the root's kind just above; the symbol carries it only as a phantom type.
    return this.#root as PlanContainer<Kind>;
  }

  /** The operations the plan authors so far: its commands less its requirements. */
  get operations(): number {
    return this.#operations;
  }

  /** The staged commands and projected result, as the worker executes them. */
  commands<Result extends PlanResult>(result: Result): PlanCommands {
    const [first] = this.#commands;
    if (this.#visibility && first !== undefined)
      return Object.freeze({
        commands: Object.freeze([]),
        result: this.#projection(result),
        visibility: Object.freeze({ target: first.target, visible: first.visible === true }),
      });
    return Object.freeze({
      commands: Object.freeze([...this.#commands]),
      result: this.#projection(result),
    });
  }

  /** The callback's result with every symbol and token replaced by the receipt's copied identity. */
  resolve<Result extends PlanResult>(
    template: Result,
    execution: PlanExecution,
  ): ResolvePlanResult<Result> {
    const resolved = (expected: unknown, actual: unknown): unknown => {
      if (expected instanceof PlanSymbol || concrete(expected)) return copiedToken(actual);
      if (Array.isArray(expected)) {
        if (!Array.isArray(actual))
          throw new EmbeddedInvariantError("Invalid planned result array");
        return Object.freeze(expected.map((item, index) => resolved(item, actual[index])));
      }
      if (!plainRecord(expected)) return expected;
      if (!plainRecord(actual)) throw new EmbeddedInvariantError("Invalid planned result object");
      return Object.freeze(
        Object.fromEntries(
          Object.keys(expected).map((key) => [key, resolved(expected[key], actual[key])]),
        ),
      );
    };
    return resolved(template, execution.result) as ResolvePlanResult<Result>;
  }

  #push(command: Wire, operation = true): number {
    if (this.#commands.length >= PLAN_COMMANDS)
      throw new EmbeddedInvalidArgumentError(
        `A mutation edits one field with at most ${PLAN_COMMANDS} commands`,
      );
    if (this.#visibility || (command.type === "groupVisibilityAssign" && this.#commands.length > 0))
      throw new EmbeddedInvalidArgumentError("A visibility edit is a group of its own");
    this.#visibility = command.type === "groupVisibilityAssign";
    this.#ordinals.push(operation ? this.#operations++ : undefined);
    this.#commands.push(Object.freeze({ ...command, slot: this.#commands.length }));
    return this.#commands.length - 1;
  }

  /**
   * The operation `symbol` names once this plan is authored as the group `group`: the group's id
   * and the operation's ordinal among the group's operations, as the device engine numbers them.
   */
  raw(symbol: PlanSymbol<string>, group: Uint8Array): Uint8Array {
    const ordinal = symbol.plan === this ? this.#ordinals[symbol.slot] : undefined;
    if (ordinal === undefined) throw new EmbeddedInvariantError("A plan symbol names no operation");
    const raw = new Uint8Array(group.length + 1);
    raw.set(group);
    raw[group.length] = ordinal;
    return raw;
  }

  /** Assigns whether the group `target` names renders: an edit that is a group of its own. */
  visibility(target: PlanToken, visible: boolean): PlanSymbol<"operation"> {
    if (typeof visible !== "boolean")
      throw new EmbeddedInvalidArgumentError("Visibility must be boolean");
    return this.#operation({
      type: "groupVisibilityAssign",
      target: external(target).token,
      visible,
    });
  }

  #operation(command: Wire): PlanSymbol<"operation"> {
    return new PlanSymbol(this, "operation", this.#push(command));
  }

  /** An insert or move: one element or node identity and the placement it now holds. */
  #placed<Id extends string, PositionId extends string>(
    idKind: Id,
    positionKind: PositionId,
    command: Wire,
  ): { readonly id: PlanSymbol<Id>; readonly positionId: PlanSymbol<PositionId> } {
    const slot = this.#push(command);
    return Object.freeze({
      id: new PlanSymbol(this, idKind, slot),
      positionId: new PlanSymbol(this, positionKind, slot),
    });
  }

  /** This plan's symbol of one of the expected kinds, or `undefined` for a token. */
  #symbol(value: unknown, ...kinds: readonly string[]): PlanSymbol<string> | undefined {
    if (!(value instanceof PlanSymbol)) return undefined;
    if (value.plan !== this) throw new EmbeddedInvalidArgumentError("Plan value is not a symbol");
    if (kinds.length > 0 && !kinds.includes(value.kind))
      throw new EmbeddedInvalidArgumentError("Plan symbol has the wrong kind");
    return value;
  }

  #requirement(observation: Observation<unknown>): Wire {
    const target = observation.target === null ? { type: "root" } : external(observation.target.id);
    switch (observation.kind) {
      case "cell":
        return {
          type: "cellRequire",
          target,
          holds: "operation",
          evidence: evidence(observation.operationId),
        };
      case "map":
        return {
          type: "mapRequire",
          target,
          key: this.#key(observation.key),
          holds: "operation",
          evidence: evidence(observation.operationId),
        };
      case "set":
        return {
          type: "setRequire",
          target,
          value: this.#value(observation.member),
          holds: "operation",
          evidence: evidence(observation.operationId),
        };
      case "tree":
        return {
          type: "treeRequire",
          target,
          node: external(observation.node).token,
          holds: "operation",
          evidence: evidence(observation.positionId),
        };
      case "sequence":
        return {
          type: "sequenceRequire",
          target,
          element: external(observation.element).token,
          holds: "operation",
          evidence: evidence(observation.positionId),
        };
      case "sequenceRange":
        return {
          type: "sequenceRangeRequire",
          target,
          from: external(observation.from).token,
          to: external(observation.to).token,
          holds: "members",
          members: observation.members.map((member) => external(member).token),
        };
      case "textRange":
        return {
          type: "textRangeRequire",
          target,
          from: external(observation.from).token,
          to: external(observation.to).token,
          holds: "members",
          members: observation.members.map(({ operationId, scalarOffset }) => ({
            operationId: external(operationId).token,
            scalarOffset,
          })),
        };
      default:
        throw new EmbeddedInvalidArgumentError(
          "A requirement observes a cell, a map key, a set member, a tree node, a sequence element, or a range",
        );
    }
  }

  #target(input: unknown, kind: string): Wire {
    const symbol = this.#symbol(input, kind);
    if (symbol === undefined) return external(input);
    return symbol.slot === ROOT ? { type: "root" } : { type: "slot", slot: symbol.slot };
  }

  #ref(input: unknown, ...kinds: readonly string[]): Wire {
    const symbol = this.#symbol(input, ...kinds);
    if (symbol === undefined) return external(input);
    if (symbol.slot === ROOT)
      throw new EmbeddedInvalidArgumentError("The root is not a plan reference");
    return { type: "slot", slot: symbol.slot, output: output(symbol.kind) };
  }

  #scalar(input: PlanScalar): Wire {
    const offset = input?.scalarOffset;
    if (!Number.isSafeInteger(offset) || offset < 0 || offset > 32767)
      throw new EmbeddedInvalidArgumentError("Invalid planned scalar selector");
    const symbol = this.#symbol(input.operationId, "text-write");
    return symbol === undefined
      ? {
          type: "externalScalar",
          selector: { operationId: external(input.operationId).token, scalarOffset: offset },
        }
      : { type: "slot", slot: symbol.slot, output: "scalar", scalarOffset: offset };
  }

  #scalars(values: readonly PlanScalarRun[]): Wire[] {
    if (!Array.isArray(values) || values.length === 0 || values.length > 4096)
      throw new EmbeddedInvalidArgumentError("Invalid planned scalar selection");
    return values.map((value) => {
      const { count } = value;
      if (!Number.isSafeInteger(count) || count < 1 || value.scalarOffset + count > 32768)
        throw new EmbeddedInvalidArgumentError("Invalid planned scalar run");
      return { ref: this.#scalar(value), count };
    });
  }

  #anchor<Anchor>(
    input: { readonly type: string; readonly anchor?: Anchor },
    ref: (anchor: Anchor) => Wire,
  ): Wire {
    if (input?.type === "start" || input?.type === "end") return { type: input.type };
    if ((input?.type !== "before" && input?.type !== "after") || input.anchor === undefined)
      throw new EmbeddedInvalidArgumentError("Invalid relative position");
    return { type: input.type, ref: ref(input.anchor) };
  }

  #key(key: unknown): string {
    if (typeof key !== "string") throw new EmbeddedInvalidArgumentError("Map key must be a string");
    return key;
  }

  #affinity(value: Affinity): Affinity {
    if (typeof value !== "object" || value === null)
      throw new EmbeddedInvalidArgumentError(
        "Text marks require a key and explicit boundary affinity",
      );
    return { start: boundary(value.start), end: boundary(value.end) };
  }

  /** An authored value, tagged; a plan-local container or a concrete ref becomes a reference. */
  #value(input: unknown): Wire {
    const tagged = primitive(input);
    if (tagged !== undefined) return tagged;
    const symbol = this.#symbol(input);
    if (symbol !== undefined) {
      if (!symbol.kind.startsWith("container:"))
        throw new EmbeddedInvalidArgumentError("Plan value is not a container");
      return {
        type: "container",
        kind: symbol.kind.slice("container:".length),
        ref: this.#ref(input),
      };
    }
    if (concrete(input)) return external(input);
    if (Array.isArray(input))
      return { type: "array", items: input.map((item) => this.#value(item)) };
    if (!plainRecord(input)) throw new EmbeddedInvalidArgumentError("Invalid planned value");
    if ("id" in input && "kind" in input && concrete(input.id) !== undefined)
      return { type: "container", kind: input.kind, ref: external(input.id) };
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({ key, value: this.#value(value) })),
    };
  }

  #projection(input: unknown): Wire {
    if (this.#symbol(input) !== undefined) return this.#ref(input);
    if (concrete(input)) return external(input);
    const tagged = primitive(input);
    if (tagged !== undefined) return tagged;
    if (Array.isArray(input))
      return { type: "array", items: input.map((item) => this.#projection(item)) };
    if (!plainRecord(input))
      throw new EmbeddedInvalidArgumentError("Group result must be a plain projected value");
    return {
      type: "object",
      entries: Object.entries(input).map(([key, value]) => ({
        key,
        value: this.#projection(value),
      })),
    };
  }
}

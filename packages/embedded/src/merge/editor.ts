import { EmbeddedInvalidArgumentError } from "../lib/error";
import type {
  ContainerRef,
  ElementId,
  FieldValue,
  GroupId,
  Identity,
  NodeId,
  OperationId,
  PointObservation,
  RangeObservation,
  ScalarRun,
  ScalarSelector,
  SequenceEntry,
} from "./binding";
import type { ContainerKind } from "./operation";
import { Plan, PlanSymbol, type PlanGroup, type PlanToken } from "./plan";
import { Token, type Scope, type TokenKind } from "./token";
import type * as wire from "./wire";

/** A collaborative field's declared kind, as a schema names it. */
export type FieldKind = "count" | "doc" | "set" | "text";

type Affinity = { start: "fixed" | "expand"; end: "fixed" | "expand" };
type Position<K extends "sequence" | "tree"> = Identity<unknown, `position:${K}`>;

/** Where a text insertion lands: an end of the text, or beside a scalar it holds. */
export type TextAnchor =
  | { readonly type: "start" | "end" }
  | { readonly type: "before" | "after"; readonly anchor: ScalarSelector<unknown> };

/** Where a sequence or tree insertion lands: an end, or beside a placement it holds. */
export type PlacementAnchor<K extends "sequence" | "tree"> =
  | { readonly type: "start" | "end" }
  | { readonly type: "before" | "after"; readonly anchor: Position<K> };

/** The document's root map, as a target of the container nouns. */
export type EditorRoot = { readonly __root: true };

/** A container an edit targets: the root, or a container a read or an earlier edit named. */
export type Target<K extends ContainerKind> = ContainerRef<unknown, K> | EditorRoot;

/** The scalar a text renders at an index, and its value. */
export type LocatedScalar = {
  readonly id: Identity<unknown, "scalar"> & ScalarSelector<unknown>;
  readonly value: string;
};
type Written = { readonly id: OperationId<unknown>; readonly scalarCount: number };
type Placed<K extends "sequence" | "tree"> = {
  readonly id: K extends "sequence" ? ElementId<unknown> : NodeId<unknown>;
  readonly positionId: Position<K>;
};
type Op = Promise<OperationId<unknown>>;
type Value = FieldValue<unknown>;
type Runs = readonly ScalarRun<unknown>[];

/** What every editor states: requirements, and whether its writer's earlier groups render. */
interface Common {
  /**
   * Admits the edit only while the observed slot is still held by the observed contribution, or
   * still held by none.
   */
  require(observation: PointObservation<unknown>, holds: "operation"): Promise<void>;
  /** Admits the edit only while exactly the observed members sit between the range's gaps. */
  require(observation: RangeObservation<unknown>, holds: "members"): Promise<void>;
  readonly group: {
    readonly visibility: {
      /** Whether an earlier group of this field's writer renders: an edit of its own. */
      assign(args: { targetGroupId: GroupId<unknown>; visible: boolean }): Op;
    };
  };
}

interface TextVerbs {
  /** Inserts text at an anchor; its scalars are `{ operationId: id, scalarOffset }`. */
  insert(args: { target: Target<"text">; at: TextAnchor; text: string }): Promise<Written>;
  retract(args: { target: Target<"text">; scalars: Runs }): Op;
  readonly mark: {
    assign(args: {
      target: Target<"text">;
      scalars: Runs;
      key: string;
      value: Value;
      affinity: Affinity;
      basis?: string;
    }): Op;
    retract(args: { target: Target<"text">; scalars: Runs; key: string; affinity: Affinity }): Op;
  };
  /** The scalar the text renders at `index`: what an edit anchors to write there. */
  locate(args: { target: Target<"text">; index: number | bigint }): Promise<LocatedScalar | null>;
}

/** The edits one mutation makes to a text field: its root's verbs. */
export interface TextEditor extends Common {
  insert(args: { at: TextAnchor; text: string }): Promise<Written>;
  retract(args: { scalars: Runs }): Op;
  readonly mark: {
    assign(args: {
      scalars: Runs;
      key: string;
      value: Value;
      affinity: Affinity;
      basis?: string;
    }): Op;
    retract(args: { scalars: Runs; key: string; affinity: Affinity }): Op;
  };
  locate(args: { index: number | bigint }): Promise<LocatedScalar | null>;
}

/** What a query reads of a text field: the scalar its text renders at an index. */
export interface TextReader {
  locate(args: { index: number | bigint }): Promise<LocatedScalar | null>;
}

/** What a query reads of a document field: where its texts and sequences render an index. */
export interface DocReader {
  readonly root: EditorRoot;
  readonly text: { locate: TextVerbs["locate"] };
  readonly sequence: { locate: DocEditor["sequence"]["locate"] };
}

/** The edits one mutation makes to a count field. */
export interface CountEditor extends Common {
  add(args: { delta: bigint }): Op;
}

/** The edits one mutation makes to a set field whose members are `Member`. */
export interface SetEditor<Member> extends Common {
  add(args: { value: Member }): Op;
  retract(args: { value: Member }): Op;
}

/**
 * The edits one mutation makes to a document field: its root map's verbs, and a noun per
 * container kind that creates one (`cell()`, `text()`, ...) and edits one it targets.
 */
export interface DocEditor extends Common {
  readonly root: EditorRoot;
  assign(args: { key: string; value: Value; basis?: string }): Op;
  retract(args: { key: string }): Op;
  readonly cell: (() => Promise<ContainerRef<unknown, "cell">>) & {
    assign(args: { target: Target<"cell">; value: Value; basis?: string }): Op;
  };
  readonly count: (() => Promise<ContainerRef<unknown, "count">>) & {
    add(args: { target: Target<"count">; delta: bigint }): Op;
  };
  readonly set: (() => Promise<ContainerRef<unknown, "set">>) & {
    add(args: { target: Target<"set">; value: Value }): Op;
    retract(args: { target: Target<"set">; value: Value }): Op;
  };
  readonly map: (() => Promise<ContainerRef<unknown, "map">>) & {
    assign(args: { target: Target<"map">; key: string; value: Value; basis?: string }): Op;
    retract(args: { target: Target<"map">; key: string }): Op;
  };
  readonly text: (() => Promise<ContainerRef<unknown, "text">>) & TextVerbs;
  readonly sequence: (() => Promise<ContainerRef<unknown, "sequence">>) & {
    insert(args: {
      target: Target<"sequence">;
      at: PlacementAnchor<"sequence">;
      value: Value;
    }): Promise<Placed<"sequence">>;
    move(args: {
      target: Target<"sequence">;
      element: ElementId<unknown>;
      at: PlacementAnchor<"sequence">;
    }): Promise<Placed<"sequence">>;
    retract(args: { target: Target<"sequence">; element: ElementId<unknown> }): Op;
    /** The element the sequence renders at `index`, with the placement it renders at. */
    locate(args: {
      target: Target<"sequence">;
      index: number | bigint;
    }): Promise<SequenceEntry<unknown, Value> | null>;
  };
  readonly tree: (() => Promise<ContainerRef<unknown, "tree">>) & {
    insert(args: {
      target: Target<"tree">;
      parent: NodeId<unknown> | null;
      at: PlacementAnchor<"tree">;
      value: Value;
    }): Promise<Placed<"tree">>;
    move(args: {
      target: Target<"tree">;
      node: NodeId<unknown>;
      parent: NodeId<unknown> | null;
      at: PlacementAnchor<"tree">;
    }): Promise<Placed<"tree">>;
    retract(args: { target: Target<"tree">; node: NodeId<unknown> }): Op;
  };
}

/** Where an editor's edits go and what its reads answer. */
export interface EditorPort {
  /** The group the edits become and the scope it names; asked once, at the first edit. */
  open(): Promise<{ readonly group: Uint8Array; readonly scope: Scope }>;
  /** One read of the field as it stands, before this mutation's edits. */
  read<K extends ContainerKind, M extends wire.Method<K>>(
    request: wire.Request<unknown, K, M>,
  ): Promise<wire.Result<unknown, K, M>>;
}

const ROOT_KINDS = { doc: "map", text: "text", count: "count", set: "set" } as const;

const TOKEN_KINDS: Readonly<Record<string, TokenKind>> = {
  "text-write": "operation",
  operation: "operation",
  "sequence-element": "element",
  "tree-node": "node",
  "sequence-placement": "position",
  "tree-placement": "position",
};

/** A causal identity, as a value carries it: opaque bytes and their key. */
const token = (value: unknown): value is PlanToken =>
  value !== null &&
  typeof value === "object" &&
  "bytes" in value &&
  "key" in value &&
  value.bytes instanceof ArrayBuffer &&
  typeof value.key === "string";

const plain = (value: unknown): value is Record<string, unknown> => {
  if (value === null || typeof value !== "object" || Array.isArray(value)) return false;
  const prototype = Object.getPrototypeOf(value);
  return prototype === Object.prototype || prototype === null;
};

/**
 * One collaborative field's edits within one mutation: a plan its verbs append to, authored as
 * one group when the mutation commits. A verb returns the identities it names, as `ctx.db.insert`
 * returns an id: the group they belong to is fixed at the first edit, so an identity is final the
 * moment it is returned, a later edit of the same mutation targets or anchors on it, and the
 * mutation may return it. Every `ctx.db.field` of one field in one mutation answers the same
 * editor, and its reads see the field as it stood before the mutation.
 */
export class Editor {
  readonly #plan: Plan<ContainerKind, Value>;
  readonly #group: PlanGroup<ContainerKind, Value>;
  /** Each identity a verb returned, by key, as the plan symbol it stands for. */
  readonly #symbols = new Map<string, PlanSymbol<string>>();
  #opened: Promise<{ readonly group: Uint8Array; readonly scope: Scope }> | undefined;
  #scope: { readonly group: Uint8Array; readonly scope: Scope } | undefined;

  readonly cell: DocEditor["cell"];
  readonly count: DocEditor["count"];
  readonly set: DocEditor["set"];
  readonly map: DocEditor["map"];
  readonly text: DocEditor["text"];
  readonly sequence: DocEditor["sequence"];
  readonly tree: DocEditor["tree"];
  readonly mark: TextEditor["mark"];
  readonly group: Common["group"];

  constructor(
    readonly kind: FieldKind,
    private readonly port: EditorPort,
  ) {
    this.#plan = new Plan(ROOT_KINDS[kind]);
    const group = this.#plan.group;
    this.#group = group;
    const create =
      <K extends ContainerKind>(make: () => PlanSymbol<`container:${K}`>) =>
      (): Promise<ContainerRef<unknown, K>> =>
        this.#edit(make);
    // The plan checks every argument at runtime; its signatures name plan symbols where the
    // editor's name identities, which `#local` reads back as the symbols they stand for.
    const call =
      <K extends ContainerKind, R>(verb: (args: never) => unknown, kind: K) =>
      ({ target, ...args }: { target: Target<K> } & object): Promise<R> =>
        this.#edit(() =>
          (verb as (args: object) => unknown)({
            ...this.#local(args),
            target: this.#target(target, kind),
          }),
        );
    const text: TextVerbs = {
      insert: call(group.text.insert, "text"),
      retract: call(group.text.retract, "text"),
      mark: {
        assign: call(group.text.mark.assign, "text"),
        retract: call(group.text.mark.retract, "text"),
      },
      locate: ({ target, index }) => this.#locate(target, "text", index),
    };
    this.text = Object.assign(
      create<"text">(() => group.text()),
      text,
    );
    this.mark = Object.freeze({
      assign: (args: Parameters<TextEditor["mark"]["assign"]>[0]) =>
        text.mark.assign({ ...args, target: this.root }),
      retract: (args: Parameters<TextEditor["mark"]["retract"]>[0]) =>
        text.mark.retract({ ...args, target: this.root }),
    });
    this.cell = Object.assign(
      create<"cell">(() => group.cell()),
      { assign: call<"cell", OperationId<unknown>>(group.cell.assign, "cell") },
    );
    this.count = Object.assign(
      create<"count">(() => group.count()),
      { add: call<"count", OperationId<unknown>>(group.count.add, "count") },
    );
    this.set = Object.assign(
      create<"set">(() => group.set()),
      {
        add: call<"set", OperationId<unknown>>(group.set.add, "set"),
        retract: call<"set", OperationId<unknown>>(group.set.retract, "set"),
      },
    );
    this.map = Object.assign(
      create<"map">(() => group.map()),
      {
        assign: call<"map", OperationId<unknown>>(group.map.assign, "map"),
        retract: call<"map", OperationId<unknown>>(group.map.retract, "map"),
      },
    );
    this.sequence = Object.assign(
      create<"sequence">(() => group.sequence()),
      {
        insert: call<"sequence", Placed<"sequence">>(group.sequence.insert, "sequence"),
        move: call<"sequence", Placed<"sequence">>(group.sequence.move, "sequence"),
        retract: call<"sequence", OperationId<unknown>>(group.sequence.retract, "sequence"),
        locate: ({ target, index }: { target: Target<"sequence">; index: number | bigint }) =>
          this.#locate(target, "sequence", index),
      },
    );
    this.tree = Object.assign(
      create<"tree">(() => group.tree()),
      {
        insert: call<"tree", Placed<"tree">>(group.tree.insert, "tree"),
        move: call<"tree", Placed<"tree">>(group.tree.move, "tree"),
        retract: call<"tree", OperationId<unknown>>(group.tree.retract, "tree"),
      },
    );
    this.group = Object.freeze({
      visibility: Object.freeze({
        assign: ({
          targetGroupId,
          visible,
        }: {
          targetGroupId: GroupId<unknown>;
          visible: boolean;
        }): Op => this.#edit(() => this.#plan.visibility(targetGroupId, visible)),
      }),
    });
  }

  /** The document's root map, as a target of the container nouns. */
  get root(): EditorRoot {
    return this.#plan.root(this.#plan.rootKind) as unknown as EditorRoot;
  }

  /** Whether no edit was made: an editor with no commands authors no group. */
  get empty(): boolean {
    return this.#plan.empty;
  }

  /** The operations the edits so far author: a later read sees exactly these. */
  get operations(): number {
    return this.#plan.operations;
  }

  /** The group the edits become, once the first edit fixed it. */
  get scope(): { readonly group: Uint8Array; readonly scope: Scope } | undefined {
    return this.#scope;
  }

  /** The plan as the engines execute it. */
  plan(): string {
    return JSON.stringify(this.#plan.commands(null));
  }

  require(observation: PointObservation<unknown>, holds: "operation"): Promise<void>;
  require(observation: RangeObservation<unknown>, holds: "members"): Promise<void>;
  async require(
    observation: PointObservation<unknown> | RangeObservation<unknown>,
    holds: "operation" | "members",
  ): Promise<void> {
    const ranged = observation.kind === "sequenceRange" || observation.kind === "textRange";
    if (holds !== (ranged ? "members" : "operation"))
      throw new EmbeddedInvalidArgumentError(
        "A range requirement holds by members; any other holds by operation",
      );
    await this.#edit(() => {
      if (ranged) this.#group.require(observation, "members");
      else this.#group.require(observation, "operation");
      return null;
    });
  }

  insert(args: { at: TextAnchor; text: string }): Promise<Written> {
    return this.text.insert({ ...args, target: this.root });
  }

  locate(args: { index: number | bigint }): Promise<LocatedScalar | null> {
    return this.text.locate({ ...args, target: this.root });
  }

  retract(args: { scalars: Runs } | { value: Value } | { key: string }): Op {
    const target = this.root;
    if (this.kind === "text" && "scalars" in args)
      return this.text.retract({ scalars: args.scalars, target });
    if (this.kind === "set" && "value" in args)
      return this.set.retract({ value: args.value, target });
    if (this.kind === "doc" && "key" in args) return this.map.retract({ key: args.key, target });
    return Promise.reject(unsupported("retract", this.kind));
  }

  add(args: { delta: bigint } | { value: Value }): Op {
    const target = this.root;
    if (this.kind === "count" && "delta" in args)
      return this.count.add({ delta: args.delta, target });
    if (this.kind === "set" && "value" in args) return this.set.add({ value: args.value, target });
    return Promise.reject(unsupported("add", this.kind));
  }

  assign(args: { key: string; value: Value; basis?: string }): Op {
    return this.map.assign({ ...args, target: this.root });
  }

  /**
   * Stages one command, then fixes the group and answers the identities it names. The plan judges
   * the command before the group is fixed, so a refused verb never takes a replay's carried
   * effect; commands stage in the order verbs are called.
   */
  async #edit<T>(run: () => unknown): Promise<T> {
    const staged = run();
    this.#opened ??= this.port.open().then((opened) => (this.#scope = opened));
    const opened = await this.#opened;
    // A minted result has the shape its verb's signature names: the plan's, symbol for identity.
    return this.#mint(staged, opened) as T;
  }

  async #locate<K extends "text" | "sequence">(
    target: Target<K>,
    kind: K,
    index: number | bigint,
  ): Promise<never> {
    const at = typeof index === "bigint" ? index : BigInt(index);
    const ref = this.#ref(target, kind);
    if (ref !== null && this.#symbols.has(ref.id.key))
      throw new EmbeddedInvalidArgumentError(
        "A container this mutation created holds nothing to locate before it commits",
      );
    const request: wire.Request<unknown, "text" | "sequence", "locate"> = {
      address: { kind, ref },
      method: "locate",
      args: { index: at },
    };
    return (await this.port.read(request)) as never;
  }

  #ref<K extends ContainerKind>(target: Target<K>, kind: K): ContainerRef<unknown, K> | null {
    if (target === this.root) return null;
    if (!("id" in target) || target.kind !== kind || !token(target.id))
      throw new EmbeddedInvalidArgumentError(`A ${kind} edit targets a ${kind} container`);
    return target;
  }

  /** The target a verb names, as the plan takes it. */
  #target<K extends ContainerKind>(target: Target<K>, kind: K) {
    const ref = this.#ref(target, kind);
    if (ref === null) return this.#plan.root(kind);
    const symbol = this.#symbols.get(ref.id.key);
    // A symbol this editor minted for a container of `kind` names that container.
    return (symbol ?? ref.id) as PlanSymbol<`container:${K}`> | PlanToken;
  }

  /** An argument with every identity this editor handed out read back as the symbol it names. */
  #local<T>(value: T): T {
    const local = (input: unknown): unknown => {
      if (token(input)) return this.#symbols.get(input.key) ?? input;
      if (Array.isArray(input)) return input.map(local);
      if (!plain(input)) return input;
      const id = input.id;
      if (Object.keys(input).length === 2 && "kind" in input && token(id)) {
        const symbol = this.#symbols.get(id.key);
        if (symbol !== undefined) return symbol;
      }
      return Object.fromEntries(Object.entries(input).map(([key, item]) => [key, local(item)]));
    };
    // Only identities change: every other value keeps the shape the verb's signature names.
    return local(value) as T;
  }

  /** A verb's result with every plan symbol minted into the identity it names in the group. */
  #mint(value: unknown, opened: { readonly group: Uint8Array; readonly scope: Scope }): unknown {
    if (value instanceof PlanSymbol) {
      const container = value.kind.startsWith("container:")
        ? value.kind.slice("container:".length)
        : undefined;
      const minted = Token.identity(
        container === undefined ? (TOKEN_KINDS[value.kind] ?? "operation") : "container",
        opened.scope,
        this.#plan.raw(value, opened.group),
      );
      this.#symbols.set(minted.key, value);
      return container === undefined ? minted : Object.freeze({ id: minted, kind: container });
    }
    if (Array.isArray(value)) return value.map((item) => this.#mint(item, opened));
    if (!plain(value)) return value;
    return Object.freeze(
      Object.fromEntries(
        Object.entries(value).map(([key, item]) => [key, this.#mint(item, opened)]),
      ),
    );
  }
}

function unsupported(verb: string, kind: FieldKind): EmbeddedInvalidArgumentError {
  return new EmbeddedInvalidArgumentError(`${verb} does not edit a ${kind} field`);
}

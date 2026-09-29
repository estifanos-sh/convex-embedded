import { EmbeddedInvalidArgumentError } from "../lib/error";
import type { PointObservation, RangeObservation } from "./binding";
import type { ContainerKind } from "./operation";
import {
  Plan,
  type PlanContainer,
  type PlanGroup,
  type PlanScalarRun,
  type PlanSymbol,
  type PlanTextAnchor,
  type PlanValue,
} from "./plan";

/** A collaborative field's declared kind, as a schema names it. */
export type FieldKind = "count" | "doc" | "set" | "text";

type Affinity = { start: "fixed" | "expand"; end: "fixed" | "expand" };

const ROOT_KINDS = { doc: "map", text: "text", count: "count", set: "set" } as const;

/** What every editor states: requirements the group is admitted under. */
interface Requiring {
  /**
   * Admits the group only while the observed slot is still held by the observed contribution, or
   * still held by none.
   */
  require(observation: PointObservation<unknown>, holds: "operation"): void;
  /** Admits the group only while exactly the observed members sit between the range's gaps. */
  require(observation: RangeObservation<unknown>, holds: "members"): void;
}

/** The edits one mutation makes to a text field: its root's authoring verbs. */
export interface TextEditor extends Requiring {
  /** Inserts text at a relative boundary; the write's scalars may be retracted or marked later. */
  insert(args: { at: PlanTextAnchor; text: string }): {
    readonly id: PlanSymbol<"text-write">;
    readonly scalarCount: number;
  };
  /** Retracts the selected scalar runs. */
  retract(args: { scalars: readonly PlanScalarRun[] }): PlanSymbol<"operation">;
  readonly mark: {
    assign(args: {
      scalars: readonly PlanScalarRun[];
      key: string;
      value: PlanValue;
      affinity: Affinity;
      basis?: string;
    }): PlanSymbol<"operation">;
    retract(args: {
      scalars: readonly PlanScalarRun[];
      key: string;
      affinity: Affinity;
    }): PlanSymbol<"operation">;
  };
}

/** The edits one mutation makes to a count field. */
export interface CountEditor extends Requiring {
  add(args: { delta: bigint }): PlanSymbol<"operation">;
}

/** The edits one mutation makes to a set field whose members are `Member`. */
export interface SetEditor<Member> extends Requiring {
  add(args: { value: Member }): PlanSymbol<"operation">;
  retract(args: { value: Member }): PlanSymbol<"operation">;
}

/**
 * The edits one mutation makes to a document field: its map root's verbs, and the plan's
 * container nouns for the containers it holds and creates.
 */
export interface DocEditor extends Requiring, Omit<PlanGroup<"map">, "require" | "root"> {
  /** The document's root map, as a target of the container nouns. */
  readonly root: PlanContainer<"map">;
  assign(args: { key: string; value: PlanValue; basis?: string }): PlanSymbol<"operation">;
  retract(args: { key: string }): PlanSymbol<"operation">;
}

/**
 * One collaborative field's edits within one mutation: a plan its verbs append to, authored as one
 * group when the mutation commits. Every `ctx.db.field` of the field in the mutation answers the
 * same editor, so a symbol one edit returns is a target or anchor of the next.
 */
export class Editor implements TextEditor, CountEditor, SetEditor<PlanValue>, DocEditor {
  readonly #plan: Plan<ContainerKind, PlanValue>;
  readonly #group: PlanGroup<ContainerKind, PlanValue>;
  readonly cell: PlanGroup["cell"];
  readonly count: PlanGroup["count"];
  readonly set: PlanGroup["set"];
  readonly map: PlanGroup["map"];
  readonly text: PlanGroup["text"];
  readonly sequence: PlanGroup["sequence"];
  readonly tree: PlanGroup["tree"];
  readonly mark: TextEditor["mark"];

  constructor(readonly kind: FieldKind) {
    this.#plan = new Plan(ROOT_KINDS[kind]);
    const group = this.#plan.group;
    this.#group = group;
    this.cell = group.cell;
    this.count = group.count;
    this.set = group.set;
    this.map = group.map;
    this.text = group.text;
    this.sequence = group.sequence;
    this.tree = group.tree;
    this.mark = Object.freeze({
      assign: (args: Parameters<TextEditor["mark"]["assign"]>[0]) =>
        group.text.mark.assign({ ...args, target: this.#plan.root("text") }),
      retract: (args: Parameters<TextEditor["mark"]["retract"]>[0]) =>
        group.text.mark.retract({ ...args, target: this.#plan.root("text") }),
    });
  }

  /** The document's root map, as a target of the container nouns. */
  get root(): PlanContainer<"map"> {
    return this.#plan.root("map");
  }

  /** Whether no edit was made: an editor with no commands authors no group. */
  get empty(): boolean {
    return this.#plan.empty;
  }

  /** The plan as the device engine executes it. */
  plan(): string {
    return JSON.stringify(this.#plan.commands(null));
  }

  require(observation: PointObservation<unknown>, holds: "operation"): void;
  require(observation: RangeObservation<unknown>, holds: "members"): void;
  require(
    observation: PointObservation<unknown> | RangeObservation<unknown>,
    holds: "operation" | "members",
  ): void {
    if (holds === "operation" && !ranged(observation)) this.#group.require(observation, holds);
    else if (holds === "members" && ranged(observation)) this.#group.require(observation, holds);
    else
      throw new EmbeddedInvalidArgumentError(
        "A range requirement holds by members; any other holds by operation",
      );
  }

  insert(args: { at: PlanTextAnchor; text: string }) {
    return this.#group.text.insert({ ...args, target: this.#plan.root("text") });
  }

  retract(args: { scalars: readonly PlanScalarRun[] }): PlanSymbol<"operation">;
  retract(args: { value: PlanValue }): PlanSymbol<"operation">;
  retract(args: { key: string }): PlanSymbol<"operation">;
  retract(
    args: { scalars: readonly PlanScalarRun[] } | { value: PlanValue } | { key: string },
  ): PlanSymbol<"operation"> {
    if (this.kind === "text" && "scalars" in args)
      return this.#group.text.retract({ scalars: args.scalars, target: this.#plan.root("text") });
    if (this.kind === "set" && "value" in args)
      return this.#group.set.retract({ value: args.value, target: this.#plan.root("set") });
    if (this.kind === "doc" && "key" in args)
      return this.#group.map.retract({ key: args.key, target: this.#plan.root("map") });
    throw unsupported("retract", this.kind);
  }

  add(args: { delta: bigint }): PlanSymbol<"operation">;
  add(args: { value: PlanValue }): PlanSymbol<"operation">;
  add(args: { delta: bigint } | { value: PlanValue }): PlanSymbol<"operation"> {
    if (this.kind === "count" && "delta" in args)
      return this.#group.count.add({ delta: args.delta, target: this.#plan.root("count") });
    if (this.kind === "set" && "value" in args)
      return this.#group.set.add({ value: args.value, target: this.#plan.root("set") });
    throw unsupported("add", this.kind);
  }

  assign(args: { key: string; value: PlanValue; basis?: string }): PlanSymbol<"operation"> {
    return this.#group.map.assign({ ...args, target: this.#plan.root("map") });
  }
}

function ranged(
  observation: PointObservation<unknown> | RangeObservation<unknown>,
): observation is RangeObservation<unknown> {
  return observation.kind === "sequenceRange" || observation.kind === "textRange";
}

function unsupported(verb: string, kind: FieldKind): EmbeddedInvalidArgumentError {
  return new EmbeddedInvalidArgumentError(`${verb} does not edit a ${kind} field`);
}

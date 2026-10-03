import { type Context, resolveWitness } from "../../merge/clock.js";
import { ROOT, type Frame } from "../../merge/frame.js";
import { hex, unhex } from "../../merge/identity.js";
import type {
  ContainerKind,
  Group,
  MergeScalar,
  Operation,
  OperationOf,
} from "../../merge/model.js";
import type { AdmissionCode } from "../../merge/refusal.js";
import { nestingOf } from "./depth.js";
import {
  type Fact,
  type Known,
  Unanswerable,
  groupOf,
  ordinalOf,
  type History,
  factOf,
  knownOf,
} from "./history.js";
import { Pending } from "./pending.js";

/**
 * A group's placement on the field's clock, with what admission later reads of it: its facts, and
 * the context it was authored against with the root that context digests to.
 */
export type Placed = {
  readonly groupId: string;
  readonly height: bigint;
  readonly known: Known;
  readonly root: string;
  readonly context: Context;
};

/**
 * What admission concludes about one update: the groups it newly places — an identical group the
 * field already holds places nothing — or the law it breaks, or that it stands on work not held.
 * `unknown` is a history that could not read a group the update names.
 */
export type Judged =
  | { readonly placed: readonly Placed[] }
  | { readonly refused: AdmissionCode }
  | { readonly deferred: true }
  | { readonly unknown: true };

type Verdict =
  | { readonly placed: Placed | null }
  | { readonly refused: AdmissionCode }
  | { readonly deferred: true };

/** One operation of the group being judged, where it stands. */
type Site = { readonly group: Group; readonly ordinal: number; readonly operation: Operation };

/** The identity `seen` reads of a group. */
type Named = Pick<Known, "id" | "actorId" | "counter">;

/** An operation a site names, as admission reads it. */
type Found = { readonly group: Named; readonly ordinal: number; readonly fact: Fact };

/** The group being judged and the actor clock its author stood on. */
type Author = { readonly group: Group; readonly clock: Context };

const KIND: Partial<Record<Operation["type"], ContainerKind>> = {
  cellAssign: "cell",
  countAdd: "count",
  setAdd: "set",
  setRetract: "set",
  mapAssign: "map",
  mapRetract: "map",
  sequenceInsert: "sequence",
  sequenceMove: "sequence",
  sequenceRetract: "sequence",
  textInsert: "text",
  textRetract: "text",
  textMarkAssign: "text",
  textMarkRetract: "text",
  treeInsert: "tree",
  treeMove: "tree",
  treeRetract: "tree",
};

/** The operations whose value may publish a container: the owners a create can have. */
const owned = (operation: Operation): MergeScalar | undefined =>
  operation.type === "cellAssign" ||
  operation.type === "setAdd" ||
  operation.type === "mapAssign" ||
  operation.type === "sequenceInsert" ||
  operation.type === "treeInsert"
    ? operation.value
    : undefined;

/** Every container a value names, in the order the value spells them. */
const references = (value: MergeScalar, into: string[] = []): string[] => {
  if (value.type === "container") into.push(value.containerId);
  if (value.type === "array") for (const item of value.items) references(item, into);
  if (value.type === "object") for (const entry of value.entries) references(entry.value, into);
  return into;
};

/** The kind a value's reference to `id` declares. */
const kindOf = (value: MergeScalar, id: string): ContainerKind | undefined => {
  if (value.type === "container") return value.containerId === id ? value.kind : undefined;
  const items =
    value.type === "array"
      ? value.items
      : value.type === "object"
        ? value.entries.map((entry) => entry.value)
        : [];
  for (const item of items) {
    const kind = kindOf(item, id);
    if (kind !== undefined) return kind;
  }
  return undefined;
};

/** A text scalar identity as its insert and the offset into it. */
const split = (scalar: string): { readonly operation: string; readonly offset: number } => {
  const slash = scalar.lastIndexOf("/");
  return { operation: scalar.slice(0, slash), offset: Number(scalar.slice(slash + 1)) };
};

const scalars = (operation: Operation): readonly string[] =>
  operation.type === "textRetract" ||
  operation.type === "textMarkAssign" ||
  operation.type === "textMarkRetract"
    ? operation.scalarIds
    : [];

/** Whether `author` had seen `group`: its clock reaches the group's counter for that actor. */
const seen = (author: Author, group: Named): boolean =>
  group.id !== author.group.id &&
  (author.clock.trie().get(unhex(group.actorId))?.counter ?? -1n) >= BigInt(group.counter);

/**
 * The laws one update must meet, each answered by looking up the groups and operations it names:
 * identity, context, epoch, root kind, the kind and container of every reference, causality, and
 * publication, and each actor's unbroken chain of counters. None renders history, so a judgement
 * costs what the update names. What depends on rendered history — whether a target, node, or span
 * is still live — is left to rendering, which holds such an operation inert (Z14).
 */
export class Admission {
  readonly #history: History;
  readonly #root: ContainerKind | undefined;

  constructor(history: History, root: ContainerKind | undefined) {
    this.#history = history;
    this.#root = root;
  }

  /** The groups beyond its context whose operations judging `group` reads. */
  static named(group: Group): ReadonlySet<string> {
    const ids = new Set<string>();
    const name = (operation: string | null) => {
      if (operation !== null && operation !== ROOT) ids.add(groupOf(operation));
    };
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign") {
        ids.add(operation.groupId);
        continue;
      }
      if ("containerId" in operation) name(operation.containerId);
      const value = owned(operation);
      if (value !== undefined) for (const id of references(value)) name(id);
      for (const scalar of scalars(operation)) name(split(scalar).operation);
      switch (operation.type) {
        case "sequenceInsert":
        case "sequenceMove":
        case "sequenceRetract":
          name(operation.elementId);
          if (operation.type !== "sequenceRetract") name(operation.afterPositionId);
          break;
        case "treeInsert":
        case "treeMove":
        case "treeRetract":
          name(operation.nodeId);
          if (operation.type !== "treeRetract") {
            name(operation.parentNodeId);
            name(operation.afterPositionId);
          }
          break;
        case "textInsert":
          if (operation.afterScalarId !== null) name(split(operation.afterScalarId).operation);
          break;
        default:
          break;
      }
    }
    ids.delete(group.id);
    return ids;
  }

  /**
   * Judge an update in the order it carries its frames. `following` names the groups the rest of
   * the same atomic request carries, which none of these may stand on. With `withhold`, a frame
   * standing on work not held is held back instead of deferring the update, as history arriving
   * in any order is.
   */
  judge(frames: readonly Frame[], following: ReadonlySet<string>, withhold = false): Judged {
    const pending = new Pending(this.#history);
    const admission = new Admission(pending, this.#root);
    const placed: Placed[] = [];
    try {
      for (const [index, frame] of frames.entries()) {
        const later = new Set(following);
        for (const next of frames.slice(index + 1)) later.add(next.group.id);
        const verdict = admission.#frame(pending, frame, later);
        if ("deferred" in verdict && withhold) {
          pending.place(frame, undefined);
          continue;
        }
        if (!("placed" in verdict)) return verdict;
        if (verdict.placed !== null) placed.push(verdict.placed);
      }
    } catch (error) {
      if (error instanceof Unanswerable) return { unknown: true };
      throw error;
    }
    return { placed };
  }

  #frame(pending: Pending, frame: Frame, later: ReadonlySet<string>): Verdict {
    const { group } = frame;
    const history = this.#history;
    if (group.epoch !== history.epoch) {
      return { refused: "foreignEpoch" };
    }
    if (hex(frame.lineage) !== history.lineage) return { refused: "foreignField" };
    const existing = history.held(group.id);
    if (existing !== undefined) {
      const same = existing.known.digest === knownOf(frame).digest;
      return same ? { placed: null } : { refused: "duplicateIdentity" };
    }
    const chain = this.#chain(frame, later);
    if (chain !== undefined) return { refused: chain };
    if (frame.witness.named.some((id) => history.height(id) === undefined)) {
      return { deferred: true };
    }
    const context = resolveWitness(
      frame.witness,
      { epoch: frame.epoch, lineage: frame.lineage },
      frame.root,
      (id) => history.height(id),
      (id) => history.cut(id),
      history.paths,
    );
    if ("refused" in context) return context;
    const own = context.context.trie().get(frame.actor)?.counter;
    const counter = BigInt(group.counter);
    // A witness that leaves the own actor to its base is judged by the chain law once it resolves.
    if (own !== undefined && own >= counter) return { refused: "selfDependency" };
    if (counter > 0n && own !== counter - 1n) return { refused: "actorChain" };
    const candidate = { ...group, dependencyGroupIds: context.dependencies };
    const law = this.#laws({ group: candidate, clock: context.context }, later);
    if (law !== undefined) return { refused: law };
    const known = pending.place(frame, context, nestingOf(candidate, pending).creates);
    return {
      placed: {
        groupId: group.id,
        height: context.height,
        known,
        root: frame.root,
        context: context.context,
      },
    };
  }

  /**
   * The laws a group's own context proves: it names no group this update carries later, nor itself,
   * and an actor's group after its first stands on the one before. A leaf reads "this actor through
   * counter N", which claims every group up to N, so a skipped counter would break that closure;
   * the predecessor itself is looked up with the rest of the context.
   */
  #chain(frame: Frame, later: ReadonlySet<string>): AdmissionCode | undefined {
    const { group, witness } = frame;
    const counter = BigInt(group.counter);
    if (witness.named.some((id) => later.has(id))) return "dependencyCycle";
    // Judged on the frame alone, never on what the field holds, so the code is the same whatever
    // order the context's other groups arrive in.
    const counters = [
      ...(witness.base !== null && hex(witness.base.subarray(0, 16)) === group.actorId
        ? [new DataView(witness.base.buffer, witness.base.byteOffset + 16, 8).getBigUint64(0)]
        : []),
      ...witness.changes
        .filter((change) => hex(change.actor) === group.actorId)
        .map((change) => change.counter),
    ];
    const own = counters.reduce<bigint | undefined>(
      (top, each) => (top === undefined || each > top ? each : top),
      undefined,
    );
    if (own !== undefined && own >= counter) return "selfDependency";
    return own === undefined || own === counter - 1n ? undefined : "actorChain";
  }

  /** The first law the author's group breaks, or `undefined` when it may be admitted. */
  #laws(author: Author, later: ReadonlySet<string>): AdmissionCode | undefined {
    const { group } = author;
    const controls = group.operations.filter(
      (operation) => operation.type === "groupVisibilityAssign",
    );
    if (controls.length > 0) {
      const [control] = controls;
      return controls.length === 1 && group.operations.length === 1 && control !== undefined
        ? this.#control(author, control, later)
        : "mixedVisibilityGroup";
    }
    for (const [ordinal, operation] of group.operations.entries()) {
      const code = this.#operation(author, { group, ordinal, operation });
      if (code !== undefined) return code;
    }
    const code = this.#publications(group);
    if (code !== undefined) return code;
    const nesting = nestingOf(group, this.#history);
    if (nesting.unknown) throw new Unanswerable();
    return nesting.exceeds ? "limitExceeded" : undefined;
  }

  #control(
    author: Author,
    control: OperationOf<"groupVisibilityAssign">,
    later: ReadonlySet<string>,
  ): AdmissionCode | undefined {
    if (later.has(control.groupId)) return "noncausalReference";
    const target = this.#placed(control.groupId);
    if (target === undefined) return "unknownReference";
    if (target.operations.some((fact) => fact.type === "groupVisibilityAssign")) {
      return "referenceKindMismatch";
    }
    if (target.actorId !== author.group.actorId) return "crossActorVisibility";
    return seen(author, target) ? undefined : "noncausalReference";
  }

  #placed(groupId: string): Known | undefined {
    const held = this.#history.held(groupId);
    return held === undefined || held.withheld ? undefined : held.known;
  }

  /** The site `id` names as `from` could see it, or why it cannot name it. */
  #site(
    author: Author,
    id: string,
    from: Site,
    accepts: readonly Operation["type"][],
    anchor = false,
  ): Found | AdmissionCode {
    const inside = from.group.operations.findIndex((operation) => operation.id === id);
    const own = from.group.operations[inside];
    const placed = own === undefined ? this.#placed(groupOf(id)) : undefined;
    const ordinal = own === undefined ? ordinalOf(id) : inside;
    const fact = own === undefined ? placed?.operations[ordinal] : factOf(own);
    const group: Named | undefined = own === undefined ? placed : from.group;
    if (group === undefined || fact === undefined) {
      return anchor ? "noncausalReference" : "unknownReference";
    }
    if (!accepts.includes(fact.type)) return "referenceKindMismatch";
    const causal = seen(author, group) || (group.id === from.group.id && ordinal < from.ordinal);
    return causal ? { group, ordinal, fact } : "noncausalReference";
  }

  #operation(author: Author, site: Site): AdmissionCode | undefined {
    const { operation } = site;
    const kind = KIND[operation.type];
    if (kind !== undefined && "containerId" in operation) {
      const code = this.#target(author, site, operation.containerId, kind);
      if (code !== undefined) return code;
    }
    const value = owned(operation);
    if (value !== undefined) {
      for (const id of references(value)) {
        const found = this.#site(author, id, site, ["containerCreate"]);
        if (typeof found === "string") return found;
        // A reference carries its kind only when its create shares the group, so a reference to
        // another group's container is judged as the republication it is before any kind.
        if (found.group.id !== site.group.id) return "ownerNotUnique";
        if (found.fact.kind !== kindOf(value, id)) return "containerKindMismatch";
      }
    }
    switch (operation.type) {
      case "sequenceInsert":
      case "sequenceMove":
      case "sequenceRetract":
        return this.#sequence(author, site, operation);
      case "treeInsert":
      case "treeMove":
      case "treeRetract":
        return this.#tree(author, site, operation);
      case "textInsert":
      case "textRetract":
      case "textMarkAssign":
      case "textMarkRetract":
        return this.#text(author, site, operation);
      default:
        return undefined;
    }
  }

  #target(
    author: Author,
    site: Site,
    containerId: string,
    kind: ContainerKind,
  ): AdmissionCode | undefined {
    if (containerId === ROOT) {
      return this.#root === undefined || this.#root === kind ? undefined : "containerKindMismatch";
    }
    const found = this.#site(author, containerId, site, ["containerCreate"]);
    if (typeof found === "string") return found;
    return found.fact.kind === kind ? undefined : "containerKindMismatch";
  }

  #sequence(
    author: Author,
    site: Site,
    operation: OperationOf<"sequenceInsert" | "sequenceMove" | "sequenceRetract">,
  ): AdmissionCode | undefined {
    if (operation.type !== "sequenceInsert") {
      const code = this.#within(author, site, operation.elementId, ["sequenceInsert"]);
      if (code !== undefined) return code;
    }
    if (operation.type === "sequenceRetract" || operation.afterPositionId === null) {
      return undefined;
    }
    const placements = ["sequenceInsert", "sequenceMove"] as const;
    return this.#within(author, site, operation.afterPositionId, placements, true);
  }

  /** `id` names an operation of an accepted type in the same container as `site`. */
  #within(
    author: Author,
    site: Site,
    id: string,
    accepts: readonly Operation["type"][],
    anchor = false,
  ): AdmissionCode | undefined {
    const found = this.#site(author, id, site, accepts, anchor);
    if (typeof found === "string") return found;
    return found.fact.containerId !== undefined &&
      "containerId" in site.operation &&
      found.fact.containerId === site.operation.containerId
      ? undefined
      : "crossContainerReference";
  }

  #tree(
    author: Author,
    site: Site,
    operation: OperationOf<"treeInsert" | "treeMove" | "treeRetract">,
  ): AdmissionCode | undefined {
    if (operation.type !== "treeInsert") {
      const code = this.#within(author, site, operation.nodeId, ["treeInsert"]);
      if (code !== undefined) return code;
    }
    if (operation.type === "treeRetract") return undefined;
    if (operation.parentNodeId !== null) {
      const code = this.#within(author, site, operation.parentNodeId, ["treeInsert"]);
      if (code !== undefined) return code;
    }
    if (operation.afterPositionId === null) return undefined;
    const placements = ["treeInsert", "treeMove"] as const;
    const code = this.#within(author, site, operation.afterPositionId, placements, true);
    if (code !== undefined) return code;
    const anchor = this.#site(author, operation.afterPositionId, site, placements);
    const parent = typeof anchor === "string" ? null : (anchor.fact.parentNodeId ?? null);
    return parent === operation.parentNodeId ? undefined : "crossContainerReference";
  }

  #text(
    author: Author,
    site: Site,
    operation: OperationOf<"textInsert" | "textRetract" | "textMarkAssign" | "textMarkRetract">,
  ): AdmissionCode | undefined {
    const inserting = operation.type === "textInsert";
    const named = inserting
      ? operation.afterScalarId === null
        ? []
        : [operation.afterScalarId]
      : scalars(operation);
    for (const scalar of named) {
      const { operation: insert, offset } = split(scalar);
      const code = this.#within(author, site, insert, ["textInsert"], inserting);
      if (code !== undefined) return code;
      const inserted = this.#site(author, insert, site, ["textInsert"]);
      const length = typeof inserted === "string" ? 0 : (inserted.fact.scalars ?? 0);
      if (!Number.isInteger(offset) || offset < 0 || offset >= length) return "scalarOutOfRange";
    }
    return undefined;
  }

  /** Each container a group creates is published exactly once in it, and owns no cycle. */
  #publications(group: Group): AdmissionCode | undefined {
    const owners = new Map<string, string>();
    const counts = new Map<string, number>();
    for (const operation of group.operations) {
      const value = owned(operation);
      if (value === undefined) continue;
      for (const id of references(value)) {
        counts.set(id, (counts.get(id) ?? 0) + 1);
        if ("containerId" in operation) owners.set(id, operation.containerId);
      }
    }
    for (const operation of group.operations) {
      if (operation.type !== "containerCreate") continue;
      if (counts.get(operation.id) !== 1) return "ownerNotUnique";
      const visited = new Set<string>();
      for (let at: string | undefined = operation.id; at !== undefined; at = owners.get(at)) {
        if (visited.has(at)) return "ownershipCycle";
        visited.add(at);
      }
    }
    return undefined;
  }
}

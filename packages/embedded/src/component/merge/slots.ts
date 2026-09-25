import { Update, type Frame } from "../../merge/frame.js";
import { Refusal } from "../../merge/refusal.js";
import { ROOT } from "../../merge/frame.js";
import { operationText } from "../../merge/frame.js";
import type { ContainerKind, MergeScalar, Operation, Priority } from "../../merge/model.js";
import type { Requirement } from "../../merge/requirement.js";
import { comparePriority } from "../../merge/priority.js";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Placed } from "./admission.js";
import { MAX_ARRAY_ITEMS, MAX_OBJECT_FIELDS, MAX_PROJECTION_BYTES } from "../../merge/limits.js";

type Field = Doc<"fields">;
type SlotRow = Doc<"slots">;

/** The key of the pseudo-slot that records which map key published a container. */
const OWNER = "\u0000owner";
/** Containers nest at most this deep before the field renders them inert. */
const DEPTH = 16;

/** The highest-priority assignment a slot has received, as its row keeps it. */
interface Best {
  readonly operationId: string;
  readonly height: bigint;
  readonly actorId: string;
  readonly counter: bigint;
  readonly ordinal: bigint;
  /** The container the assignment publishes, when its value is exactly one. */
  readonly container?: string;
  /** What the assignment adds to its field's projection, key and value, in JSON bytes. */
  readonly bytes?: number;
}

/**
 * What one slot holds: its winning assignment, or `unanswerable` once anything the rows cannot
 * judge touched it — a retraction, a value that nests a container, or an owner outside a map.
 */
interface Slot {
  best?: Best;
  unanswerable: boolean;
  owner?: { container: string; key: string; kind: ContainerKind } | "elsewhere";
  /** For a bound row: the count it bounds from above. */
  count?: bigint;
}

export type Verdict = "held" | "notHeld" | "unknown";

const priority = (best: Best): Priority => [best.height, best.actorId, best.counter, best.ordinal];

const nestsContainer = (value: MergeScalar): boolean => {
  switch (value.type) {
    case "container":
      return true;
    case "array":
      return value.items.some(nestsContainer);
    case "object":
      return value.entries.some((entry) => nestsContainer(entry.value));
    default:
      return false;
  }
};

const slotKey = (container: string, key: string) => `${container}\u0000${key}`;

/** Bound rows: a container's keys ever rendered, its items ever inserted, and the field's bytes. */
const KEYS = "\u0000keys";
const ITEMS = "\u0000items";
const BYTES = "\u0000bytes";

const utf8 = new TextEncoder();
/** The JSON bytes a scalar projects to, or a bound on them. */
const jsonBytes = (value: MergeScalar): number => {
  switch (value.type) {
    case "null":
    case "boolean":
      return 5;
    case "string":
      return utf8.encode(JSON.stringify(value.value)).length;
    case "integer":
      return value.value.length + 2;
    case "float":
      return 24;
    case "bytes":
      return value.base64.length + 2;
    case "container":
      return 2;
    case "array":
      return 2 + value.items.reduce((total, item) => total + jsonBytes(item) + 1, 0);
    case "object":
      return (
        2 +
        value.entries.reduce(
          (total, entry) =>
            total + utf8.encode(JSON.stringify(entry.key)).length + 2 + jsonBytes(entry.value),
          0,
        )
      );
  }
};

/**
 * A map or cell requirement judged from the rows it names: the slot's winning assignment and the
 * owner chain of its container, kept current as groups are placed, instead of the folded field.
 *
 * The rows answer exactly what `State.holders` answers for a map key or a cell while the slot has
 * seen only assignments of scalar values or of one published container; anything else — a
 * retraction, a container nested in a value, a container published outside a map, a visibility
 * group, or an epoch whose groups were placed without these rows — is `unknown`, and the caller
 * judges on the folded field. Heights lead the priority, so a winner never needs the history
 * behind it.
 */
export class Slots {
  readonly #overlay = new Map<string, Slot>();
  /** The row each overlay entry was read from, so writing it back reads nothing again. */
  readonly #rows = new Map<string, SlotRow | null>();
  /** Containers the groups this view places create; they cannot have rows yet. */
  readonly #created = new Set<string>();

  constructor(
    private readonly ctx: QueryCtx,
    private readonly field: Field,
  ) {}

  /** Whether this field's current epoch has every placed group recorded in slot rows. */
  get answerable(): boolean {
    return this.field.slotsEpoch === this.field.epoch;
  }

  async #slot(container: string, key: string): Promise<Slot> {
    const cached = this.#overlay.get(slotKey(container, key));
    if (cached !== undefined) return cached;
    const row = this.#created.has(container) ? null : await this.#row(container, key);
    const slot: Slot = row === null ? { unanswerable: false } : Slots.#decode(row);
    this.#rows.set(slotKey(container, key), row);
    this.#overlay.set(slotKey(container, key), slot);
    return slot;
  }

  #row(container: string, key: string): Promise<SlotRow | null> {
    return this.ctx.db
      .query("slots")
      .withIndex("by_fieldid_and_epoch_and_container_and_key", (q) =>
        q
          .eq("fieldId", this.field._id)
          .eq("epoch", this.field.epoch)
          .eq("container", container)
          .eq("key", key),
      )
      .unique();
  }

  static #decode(row: SlotRow): Slot {
    return {
      unanswerable: row.unanswerable,
      ...(row.best === undefined ? {} : { best: row.best }),
      ...(row.owner === undefined ? {} : { owner: row.owner }),
      ...(row.count === undefined ? {} : { count: row.count }),
    };
  }

  /**
   * Judge every requirement of `frames` in order, each frame after the earlier frames of the same
   * update have been applied to the slots it reads, which is where the folded judgment stands.
   */
  async judge(rootKind: ContainerKind, frames: readonly Frame[], placed: readonly Placed[]) {
    const heights = new Map(placed.map(({ groupId, height }) => [groupId, height]));
    for (const frame of frames) {
      const height = heights.get(frame.group.id);
      if (height === undefined) return "unknown" as const;
      for (const requirement of frame.requirements) {
        const verdict = await this.#holds(rootKind, requirement);
        if (verdict !== "held") return verdict;
      }
      if ((await this.#apply(frame, height)) === "unknown") return "unknown" as const;
    }
    return "held" as const;
  }

  async #holds(rootKind: ContainerKind, requirement: Requirement): Promise<Verdict> {
    if (requirement.holds !== "operation") return "unknown";
    const { selector } = requirement;
    if (selector.kind !== "map" && selector.kind !== "cell") return "unknown";
    const container = requirement.address === null ? ROOT : operationText(requirement.address);
    const kind = await this.#activeKind(rootKind, container);
    if (kind === "unknown") return "unknown";
    if (kind !== (selector.kind === "map" ? "map" : "cell")) return "notHeld";
    const slot = await this.#slot(container, selector.kind === "map" ? selector.key : "");
    if (slot.unanswerable) return "unknown";
    const holder = slot.best?.operationId;
    const wanted =
      requirement.operation === null ? undefined : operationText(requirement.operation);
    return holder === wanted ? "held" : "notHeld";
  }

  /**
   * The kind of `container` while it is active, `undefined` when it is not, or `unknown` when its
   * owner chain leaves what the rows answer. A container is active while the map key that
   * published it still renders it, up to the root.
   */
  async #activeKind(
    rootKind: ContainerKind,
    container: string,
  ): Promise<ContainerKind | undefined | "unknown"> {
    let current = container;
    let kind: ContainerKind | undefined;
    for (let depth = 0; depth <= DEPTH; depth += 1) {
      if (current === ROOT) return kind ?? rootKind;
      const { owner, unanswerable } = await this.#slot(current, OWNER);
      if (unanswerable || owner === "elsewhere") return "unknown";
      if (owner === undefined) return undefined;
      kind ??= owner.kind;
      const slot = await this.#slot(owner.container, owner.key);
      if (slot.unanswerable) return "unknown";
      if (slot.best?.container !== current) return undefined;
      current = owner.container;
    }
    return "unknown";
  }

  /** Apply one placed frame's operations to the slots they touch, in this judgment's view. */
  async #apply(frame: Frame, height: bigint): Promise<Verdict> {
    const touched = await Slots.#touch(this, frame, height);
    return touched ? "held" : "unknown";
  }

  static async #touch(slots: Slots, frame: Frame, height: bigint): Promise<boolean> {
    const { group } = frame;
    if (group.operations.some((operation) => operation.type === "groupVisibilityAssign"))
      return false;
    for (const operation of group.operations)
      if (operation.type === "containerCreate") slots.#created.add(operation.id);
    for (const operation of group.operations) {
      const change = Slots.#change(operation);
      if (change === undefined) continue;
      const { target, published } = change;
      if (target !== undefined) {
        const slot = await slots.#slot(target.container, target.key);
        if (target.unanswerable) slot.unanswerable = true;
        if (target.assign !== undefined) {
          const ordinal = BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1));
          const best: Best = {
            operationId: operation.id,
            height,
            actorId: group.actorId,
            counter: BigInt(group.counter),
            ordinal,
            ...(target.assign.container === undefined
              ? {}
              : { container: target.assign.container }),
          };
          if (slot.best === undefined || comparePriority(priority(slot.best), priority(best)) < 0) {
            const size = target.assign.bytes;
            if (slot.best === undefined && target.key !== "")
              await slots.#add(target.container, KEYS, 1n);
            await slots.#add(ROOT, BYTES, BigInt(size - (slot.best?.bytes ?? 0)));
            slot.best = { ...best, bytes: size };
          }
        }
      }
      if (published !== undefined) {
        const owner = await slots.#slot(published.container, OWNER);
        owner.owner = published.owner;
      }
      if (change.items !== undefined) await slots.#add(change.items, ITEMS, 1n);
      if (change.bytes !== undefined) await slots.#add(ROOT, BYTES, BigInt(change.bytes));
    }
    return true;
  }

  async #add(container: string, key: string, delta: bigint): Promise<void> {
    const bound = await this.#slot(container, key);
    bound.count = (bound.count ?? 0n) + delta;
  }

  /**
   * Whether every bound this view holds stays inside what a Convex document holds, so the field's
   * projection cannot cross a limit. `false` does not mean it does: the caller measures it exactly.
   */
  get within(): boolean {
    for (const [key, slot] of this.#overlay) {
      const name = key.slice(key.indexOf("\u0000") + 1);
      const count = slot.count ?? 0n;
      if (name === KEYS && count > BigInt(MAX_OBJECT_FIELDS)) return false;
      if (name === ITEMS && count > BigInt(MAX_ARRAY_ITEMS)) return false;
      if (name === BYTES && count > BigInt(MAX_PROJECTION_BYTES)) return false;
    }
    return true;
  }

  /** The slot an operation writes, and the container it publishes, if any. */
  static #change(operation: Operation):
    | {
        target?: {
          container: string;
          key: string;
          unanswerable?: true;
          assign?: { container?: string; bytes: number };
        };
        published?: { container: string; owner: NonNullable<Slot["owner"]> };
        items?: string;
        bytes?: number;
      }
    | undefined {
    switch (operation.type) {
      case "mapAssign":
      case "cellAssign": {
        const key = operation.type === "mapAssign" ? operation.key : "";
        const { value } = operation;
        if (value.type === "container") {
          return {
            target: {
              container: operation.containerId,
              key,
              ...(operation.type === "cellAssign" ? { unanswerable: true as const } : {}),
              assign: {
                container: value.containerId,
                bytes: utf8.encode(JSON.stringify(key)).length + 4,
              },
            },
            published: {
              container: value.containerId,
              owner:
                operation.type === "mapAssign"
                  ? { container: operation.containerId, key, kind: value.kind }
                  : "elsewhere",
            },
          };
        }
        return {
          target: {
            container: operation.containerId,
            key,
            ...(nestsContainer(value) ? { unanswerable: true as const } : {}),
            assign: { bytes: utf8.encode(JSON.stringify(key)).length + 2 + jsonBytes(value) },
          },
        };
      }
      case "mapRetract":
        return {
          target: { container: operation.containerId, key: operation.key, unanswerable: true },
        };
      case "setAdd":
      case "sequenceInsert":
      case "treeInsert": {
        const { value } = operation;
        return {
          items: operation.containerId,
          bytes: jsonBytes(value) + 1,
          ...(value.type === "container"
            ? { published: { container: value.containerId, owner: "elsewhere" as const } }
            : {}),
        };
      }
      case "textInsert":
        return { bytes: utf8.encode(JSON.stringify(operation.text)).length };
      case "textMarkAssign": {
        const { value } = operation;
        if (value.type === "container")
          return { published: { container: value.containerId, owner: "elsewhere" } };
        return undefined;
      }
      default:
        return undefined;
    }
  }

  /**
   * The slot rows `frames`, placed at the heights in `placed`, leave behind, not yet written;
   * `undefined` when the epoch is not recorded in slot rows, and `"unrecorded"` when these frames
   * end that, as a visibility group does.
   */
  static async plan(
    ctx: QueryCtx,
    field: Field,
    payload: ArrayBuffer,
    placed: readonly Placed[],
  ): Promise<Slots | "unrecorded" | undefined> {
    if (field.slotsEpoch !== field.epoch) return undefined;
    let frames: readonly Frame[];
    try {
      frames = Update.decode(new Uint8Array(payload)).frames;
    } catch (error) {
      if (error instanceof Refusal) return "unrecorded";
      throw error;
    }
    const slots = new Slots(ctx, field);
    const heights = new Map(placed.map(({ groupId, height }) => [groupId, height]));
    for (const frame of frames) {
      const height = heights.get(frame.group.id);
      if (height === undefined) continue;
      if (!(await Slots.#touch(slots, frame, height))) return "unrecorded";
    }
    return slots;
  }

  /** Write what {@link plan} left behind. */
  async write(ctx: MutationCtx): Promise<void> {
    const field = this.field;
    for (const [key, slot] of this.#overlay) {
      const split = key.indexOf("\u0000");
      const container = key.slice(0, split);
      const name = key.slice(split + 1);
      const row = this.#rows.get(key) ?? null;
      const value = {
        unanswerable: slot.unanswerable,
        ...(slot.best === undefined ? {} : { best: slot.best }),
        ...(slot.owner === undefined ? {} : { owner: slot.owner }),
        ...(slot.count === undefined ? {} : { count: slot.count }),
      };
      const document = { fieldId: field._id, epoch: field.epoch, container, key: name, ...value };
      if (row === null) {
        if (
          !slot.unanswerable &&
          slot.best === undefined &&
          slot.owner === undefined &&
          slot.count === undefined
        )
          continue;
        await ctx.db.insert("slots", document);
      } else if (JSON.stringify(Slots.#decode(row), bigints) !== JSON.stringify(value, bigints)) {
        await ctx.db.replace("slots", row._id, document);
      }
    }
  }
}

const bigints = (_key: string, value: unknown) =>
  typeof value === "bigint" ? value.toString() : value;

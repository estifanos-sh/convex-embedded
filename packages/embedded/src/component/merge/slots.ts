import { Update, type Frame } from "../../merge/frame.js";
import { Refusal } from "../../merge/refusal.js";
import { ROOT } from "../../merge/frame.js";
import type { MergeScalar, Operation, Priority } from "../../merge/model.js";
import { comparePriority } from "../../merge/priority.js";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { Placed } from "./admission.js";
import { MAX_ARRAY_ITEMS, MAX_OBJECT_FIELDS, MAX_PROJECTION_BYTES } from "../../merge/limits.js";

type Field = Doc<"fields">;
type SlotRow = Doc<"slots">;

/** The highest-priority assignment a slot has received, as its row keeps it. */
interface Best {
  readonly height: bigint;
  readonly actorId: string;
  readonly counter: bigint;
  readonly ordinal: bigint;
  /** What the assignment adds to its field's projection, key and value, in JSON bytes. */
  readonly bytes: number;
}

/** What one slot holds: its winning assignment, or for a bound row the count it bounds. */
interface Slot {
  best?: Best;
  count?: bigint;
}

const priority = (best: Best): Priority => [best.height, best.actorId, best.counter, best.ordinal];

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
 * The rows that bound a field's projection from above, kept current as groups are placed: each
 * map key's and cell's winning assignment, and per container the keys and items it has ever held
 * and the field's bytes. Heights lead the priority, so a winner never needs the history behind
 * it. A bound only grows, so a field the rows clear fits, and one they do not is measured.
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

  async #slot(container: string, key: string): Promise<Slot> {
    const cached = this.#overlay.get(slotKey(container, key));
    if (cached !== undefined) return cached;
    const row = this.#created.has(container) ? null : await this.#row(container, key);
    const slot: Slot = row === null ? {} : Slots.#decode(row);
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
      ...(row.best === undefined ? {} : { best: row.best }),
      ...(row.count === undefined ? {} : { count: row.count }),
    };
  }

  static async #touch(slots: Slots, frame: Frame, height: bigint): Promise<boolean> {
    const { group } = frame;
    for (const operation of group.operations)
      if (operation.type === "containerCreate") slots.#created.add(operation.id);
    for (const operation of group.operations) {
      const change = Slots.#change(operation);
      if (change === undefined) continue;
      const { target } = change;
      if (target !== undefined) {
        const slot = await slots.#slot(target.container, target.key);
        const best: Best = {
          height,
          actorId: group.actorId,
          counter: BigInt(group.counter),
          ordinal: BigInt(operation.id.slice(operation.id.lastIndexOf(":") + 1)),
          bytes: target.bytes,
        };
        if (slot.best === undefined || comparePriority(priority(slot.best), priority(best)) < 0) {
          if (slot.best === undefined && target.key !== "")
            await slots.#add(target.container, KEYS, 1n);
          await slots.#add(ROOT, BYTES, BigInt(best.bytes - (slot.best?.bytes ?? 0)));
          slot.best = best;
        }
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

  /** The slot an operation assigns, and the items and bytes it adds. */
  static #change(
    operation: Operation,
  ):
    | { target?: { container: string; key: string; bytes: number }; items?: string; bytes?: number }
    | undefined {
    switch (operation.type) {
      case "mapAssign":
      case "cellAssign": {
        const key = operation.type === "mapAssign" ? operation.key : "";
        const { value } = operation;
        const keyBytes = utf8.encode(JSON.stringify(key)).length;
        return {
          target: {
            container: operation.containerId,
            key,
            bytes: keyBytes + (value.type === "container" ? 4 : 2 + jsonBytes(value)),
          },
        };
      }
      case "setAdd":
      case "sequenceInsert":
      case "treeInsert":
        return { items: operation.containerId, bytes: jsonBytes(operation.value) + 1 };
      case "textInsert":
        return { bytes: utf8.encode(JSON.stringify(operation.text)).length };
      default:
        return undefined;
    }
  }

  /**
   * The slot rows `frames`, placed at the heights in `placed`, leave behind, not yet written;
   * `undefined` when the epoch is not recorded in slot rows, and `"unrecorded"` when these frames
   * do not decode, which ends that.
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
        ...(slot.best === undefined ? {} : { best: slot.best }),
        ...(slot.count === undefined ? {} : { count: slot.count }),
      };
      const document = { fieldId: field._id, epoch: field.epoch, container, key: name, ...value };
      if (row === null) {
        if (slot.best === undefined && slot.count === undefined) continue;
        await ctx.db.insert("slots", document);
      } else if (JSON.stringify(Slots.#decode(row), bigints) !== JSON.stringify(value, bigints)) {
        await ctx.db.replace("slots", row._id, document);
      }
    }
  }
}

const bigints = (_key: string, value: unknown) =>
  typeof value === "bigint" ? value.toString() : value;

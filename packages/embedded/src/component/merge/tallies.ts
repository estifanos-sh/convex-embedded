import type { Frame } from "../../merge/frame";
import type { Operation } from "../../merge/model";
import { MAX_ARRAY_ITEMS, MAX_OBJECT_FIELDS, MAX_PROJECTION_BYTES } from "../../merge/limits";
import { buffer } from "../../merge/identity";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import type { ArenaTallies } from "./arena";
import { Measure, type Tally } from "./measure";

type Field = Doc<"fields">;

/** The braces or quotes around the field's root, which no container's tally holds. */
const ROOT_BYTES = 2;

const none: Tally = { keys: 0, items: 0, bytes: 0 };

/**
 * The tallies a field's projection is held under, one row per container: its live keys, items
 * and JSON bytes as its arena last folded them, and on the field's own row the bytes of them all,
 * so a push that adds only bytes reads nothing more than the field it pushes to. A map, set,
 * cell, count, sequence and text are tallied exactly; a tree, and a container its publishing slot
 * no longer renders, only from above. A push bounds what it adds on top of them by its operations
 * alone, so a field they clear fits, and only one they do not is measured.
 */
export class Tallies<Ctx extends QueryCtx = QueryCtx> {
  readonly #rows = new Map<string, Promise<Doc<"tallies"> | null>>();

  constructor(
    private readonly ctx: Ctx,
    private readonly field: Field,
  ) {}

  #row(container: string): Promise<Doc<"tallies"> | null> {
    let row = this.#rows.get(container);
    if (row === undefined) {
      row = this.ctx.db
        .query("tallies")
        .withIndex("by_fieldid_and_container", (q) =>
          q.eq("fieldId", this.field._id).eq("container", buffer(container)),
        )
        .unique();
      this.#rows.set(container, row);
    }
    return row;
  }

  /**
   * Whether `frames`, applied on top of what the field last folded, stay inside what a Convex
   * document holds: each map's keys, each array's items and the field's bytes bounded from above
   * by what their operations add. `false` does not mean they do not: the caller measures.
   */
  async within(frames: readonly Frame[]): Promise<boolean> {
    const added = new Map<string, { keys: number; items: number }>();
    let bytes = 0;
    for (const { group } of frames)
      for (const operation of group.operations) {
        const adds = Tallies.#adds(operation);
        if (adds === undefined) continue;
        const held = added.get(adds.container) ?? { keys: 0, items: 0 };
        added.set(adds.container, { keys: held.keys + adds.keys, items: held.items + adds.items });
        bytes += adds.bytes;
      }
    if (ROOT_BYTES + (this.field.bytes ?? 0) + bytes > MAX_PROJECTION_BYTES) return false;
    for (const [container, adds] of added) {
      if (adds.keys === 0 && adds.items === 0) continue;
      const row = (await this.#row(container)) ?? none;
      if (adds.keys > 0 && row.keys + adds.keys > MAX_OBJECT_FIELDS) return false;
      if (adds.items > 0 && row.items + adds.items > MAX_ARRAY_ITEMS) return false;
    }
    return true;
  }

  /** What one operation can add to its container's tally at most. */
  static #adds(
    operation: Operation,
  ): { container: string; keys: number; items: number; bytes: number } | undefined {
    switch (operation.type) {
      case "mapAssign":
        return {
          container: operation.containerId,
          keys: 1,
          items: 0,
          bytes: Measure.entry(operation.key, operation.value),
        };
      case "cellAssign":
        return {
          container: operation.containerId,
          keys: 0,
          items: 0,
          bytes: Measure.scalar(operation.value),
        };
      case "setAdd":
        return {
          container: operation.containerId,
          keys: 0,
          items: 1,
          bytes: Measure.item(operation.value),
        };
      case "sequenceInsert":
        return {
          container: operation.containerId,
          keys: 0,
          items: 1,
          bytes: Measure.element(operation.value),
        };
      case "treeInsert":
        return {
          container: operation.containerId,
          keys: 0,
          items: 1,
          bytes: Measure.node(operation.value),
        };
      case "textInsert":
        return {
          container: operation.containerId,
          keys: 0,
          items: 0,
          bytes: Measure.text(operation.text),
        };
      case "countAdd":
        return {
          container: operation.containerId,
          keys: 0,
          items: 0,
          bytes: `${operation.delta}`.length + 1,
        };
      default:
        return undefined;
    }
  }

  /** Write what a fold moved each container's tally to, and the field's bytes with them. */
  async write(this: Tallies<MutationCtx>, moved: ArenaTallies): Promise<void> {
    const next = new Map<string, Tally>();
    for (const [container, delta] of moved.deltas) {
      if (delta.keys === 0 && delta.items === 0 && delta.bytes === 0) continue;
      const row = (await this.#row(container)) ?? none;
      next.set(container, {
        keys: row.keys + delta.keys,
        items: row.items + delta.items,
        bytes: row.bytes + delta.bytes,
      });
    }
    for (const [container, size] of moved.sizes) {
      const row = (await this.#row(container)) ?? none;
      next.set(container, { keys: row.keys, items: size.items, bytes: size.bytes });
    }
    let bytes = 0;
    for (const [container, tally] of next) {
      const row = await this.#row(container);
      bytes += tally.bytes - (row?.bytes ?? 0);
      if (row === null) {
        await this.ctx.db.insert("tallies", {
          fieldId: this.field._id,
          container: buffer(container),
          ...tally,
        });
      } else if (
        row.keys !== tally.keys ||
        row.items !== tally.items ||
        row.bytes !== tally.bytes
      ) {
        await this.ctx.db.patch("tallies", row._id, tally);
      }
    }
    if (bytes !== 0)
      await this.ctx.db.patch("fields", this.field._id, {
        bytes: (this.field.bytes ?? 0) + bytes,
      });
    this.#rows.clear();
  }
}

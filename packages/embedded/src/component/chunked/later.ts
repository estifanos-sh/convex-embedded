/** {@link Follow} */
import { type Address, Fold } from "../../sequence/chunk/fold";
import type { Item, ItemId } from "../../sequence/chunk/items";
import { Key, resolveRun } from "../../sequence/chunk/key";
import type { Op } from "../../sequence/chunk/op";
import type { Router } from "../../sequence/chunk/router";
import { Seg } from "../../sequence/chunk/seg";
import { type Span, Text } from "../../sequence/chunk/text";
import { Values, valueObject } from "../../sequence/values";
import type { Kind } from "../../sequence/schema";
import { Hex } from "../../lib/digest";
import type { Landed } from "./folds";
import type { Follow } from "../../../../../docs/spec/fields/log.yaml";

const SEAT = 0;

type Slot = readonly (string | number)[];

/** {@link Follow} */
export class Later {
  readonly #gone = new Map<string, Text>();
  readonly #painted = new Map<string, Text>();
  readonly #put = new Set<string>();
  readonly #cleared = new Set<string>();
  readonly #touched = new Set<string>();
  readonly #felled = new Set<string>();

  constructor(
    private readonly router: Router,
    private readonly kind: Kind,
  ) {}

  /** {@link Follow} */
  leaves({ index, ops: edits }: Landed): boolean {
    return [...edits].reverse().every(({ address, ops }) => {
      const at = Fold.named(address, [index]) ?? address;
      return [...ops].reverse().every(
        (op) =>
          this.#steady(op, at) &&
          this.#left(
            op,
            op.spans.map((span) => ({ ...span, run: resolveRun(span.run, [index]) })),
            at,
            (id) => [...at, Fold.segment(id.resolved([index]))],
          ),
      );
    });
  }

  #steady(op: Op, address: Address): boolean {
    const item = address.findIndex((key) => key.startsWith("$"));
    const tree = item < 0 ? address : address.slice(0, item);
    if (new Fold(this.kind).at(tree).kind !== "tree") return true;
    if (op.kind === "drop") this.#felled.add(JSON.stringify(tree));
    return op.kind === "drop" || !this.#felled.has(JSON.stringify(tree));
  }

  #left(op: Op, spans: readonly Span[], address: Address, item: (id: ItemId) => Address): boolean {
    switch (op.kind) {
      case "insert":
        if (!this.#touch(address)) return false;
        return spans.every((span) => Later.#held(this.#gone, span, address, this.router) === 0);
      case "delete":
        if (!this.#touch(address)) return false;
        for (const span of spans) this.#take(this.#gone, span, address);
        return true;
      case "mark": {
        if (!this.#touch(address)) return false;
        const on = [op.key, ...address];
        const left = spans.some((span) => this.#marked(span, on, address));
        for (const span of spans) this.#take(this.#painted, span, on);
        return left;
      }
      case "put":
      case "nest":
        return op.items.every((each) => this.#seated(each, item(each.id)));
      case "move":
      case "hang":
        return this.#writes([...item(op.id), SEAT]);
      case "drop":
        return op.items.ids.every((id) => this.#clears(item(id)));
      case "set":
        return this.#writes([...item(op.id), op.key]);
      case "keyed": {
        const at = [...(op.item === undefined ? address : item(op.item)), ...op.path];
        switch (op.edit.kind) {
          case "unset":
            return this.#clears(at);
          case "add":
          case "remove":
            return this.#writes([...at, Hex.encode(Values.encode(op.edit.value))]);
          case "assign":
          case "count":
          case "reach":
            return this.#writes(at);
        }
      }
      case "ahead":
        return false;
    }
  }

  #seated({ value }: Item, at: Address): boolean {
    return [SEAT, ...Object.keys(valueObject(value) ?? {})].every((key) =>
      this.#writes([...at, key]),
    );
  }

  /** {@link Follow} */
  #touch(slot: Slot): boolean {
    let free = true;
    for (let depth = 0; depth <= slot.length; depth += 1) {
      const above = JSON.stringify(slot.slice(0, depth));
      free &&= !this.#cleared.has(above);
      this.#touched.add(above);
    }
    return free;
  }

  #writes(slot: Slot): boolean {
    const name = JSON.stringify(slot);
    const free = this.#touch(slot) && !this.#put.has(name);
    this.#put.add(name);
    return free;
  }

  #clears(path: Slot): boolean {
    const name = JSON.stringify(path);
    const free = !this.#touched.has(name) && this.#touch(path);
    this.#cleared.add(name);
    return free;
  }

  #marked(span: Span, on: Address, address: Address): boolean {
    const painted = this.#painted.get(Later.#at(span, on));
    const bare = painted?.gaps(span, painted.held(this.router, span)) ?? [
      [span.off, span.off + span.len] as const,
    ];
    return bare.some(([lo, hi]) => {
      const part = { run: span.run, off: lo, len: hi - lo };
      return Later.#held(this.#gone, part, address, this.router) < part.len;
    });
  }

  #take(from: Map<string, Text>, span: Span, on: Address): void {
    const at = Later.#at(span, on);
    let taken = from.get(at);
    if (taken === undefined) from.set(at, (taken = new Text()));
    taken.strike(this.router, span);
    taken.keep(this.router, new Seg(span.run, span.off, span.len, ""));
  }

  static #held(
    this: void,
    from: ReadonlyMap<string, Text>,
    span: Span,
    on: Address,
    router: Router,
  ): number {
    const pieces = from.get(Later.#at(span, on))?.held(router, span).pieces ?? [];
    return pieces.reduce((n, piece) => n + piece.len, 0);
  }

  static #at(this: void, span: Span, on: Address): string {
    return JSON.stringify([Key.char(span.run, span.off).inc ?? null, ...on]);
  }
}

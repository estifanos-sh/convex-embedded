import type { Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Writer as Bytes } from "../lib/writer";
import { plain } from "../sequence/diff";
import { Fits } from "../sequence/fits";
import { Id, type Writer } from "../sequence/id";
import { Key } from "../sequence/key";
import { Logged } from "../sequence/logged";
import { type Path, resolvedBytes } from "../sequence/op";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import { Writers } from "../sequence/v2/codec";
import { Edit, type EditForm, type ListEdit, MarkEdit, scalars } from "../sequence/v2/ops";
import { Texts } from "./sequenced/texts";
import type { Items } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Planned as PlannedLaw,
  Undeclared,
  Unplaced,
} from "../../../../docs/spec/sync/reset.md";

/** One write placing a kept value: its record's changes, the clock they mint from, and how many. */
export interface Planned {
  readonly changes: Uint8Array;
  readonly clock: number;
  readonly minted: number;
}

/** An edit of the plan and the clock of the first id it mints, or would mint. */
interface Step {
  readonly edit: Edit;
  readonly first: number;
}

const encoder = new TextEncoder();

/**
 * The writes that place a kept value again on its field, as its hosted writer authors them
 * ({@link PlannedLaw}): its edits on the field's empty value, each id minted on from `clock` in the
 * order Convex's own write of the value on an empty field mints them (a text's scalars; a list's
 * items in one placement, then each item's members; a tree's nodes by parent in pre-order, then
 * their members), packed in order into records each of which its log row and `recordCommands`
 * take, and at most `arrayItems` list or tree items ({@link Items}), a text's insert or a placement
 * split where the next record's room ends. Every edit names
 * the ids it stands on, so a write reads nothing of its field and costs what it places. A value
 * its declared kind does not hold, or past a bound no split brings it under, is refused before any
 * write ({@link Unplaced}, {@link Undeclared}).
 */
export class Plan {
  readonly #steps: Step[] = [];
  #clock: number;

  private constructor(
    private readonly writer: Writer,
    clock: number,
  ) {
    this.#clock = clock;
  }

  static of(this: void, value: Value, kind: Kind, writer: Writer, clock: number): Planned[] {
    Fits.check(kind, value);
    const plan = new Plan(writer, clock);
    plan.#container([], kind, value, false);
    return plan.#pack(Texts.of(kind) !== undefined);
  }

  static #mismatch(this: void, kind: Kind): never {
    throw new EmbeddedInvalidArgumentError(
      `a kept value is not the ${kind.kind} its field declares`,
    );
  }

  /** A mark's scalar offset, or nothing when it is not one. */
  static #offset(this: void, value: Value | undefined): number | undefined {
    return typeof value === "number" && Number.isSafeInteger(value) && value >= 0
      ? value
      : undefined;
  }

  #push(path: Path, form: EditForm, minted = 0): number {
    const first = this.#clock;
    this.#steps.push({ edit: new Edit(path, form), first });
    this.#clock += minted;
    return first;
  }

  #insert(path: Path, text: string): number {
    if (text === "") return this.#clock;
    const first = new Id(this.writer, this.#clock);
    return this.#push(
      path,
      { kind: "text", edit: { kind: "insert", left: undefined, first, text } },
      scalars(text),
    );
  }

  /** `fresh`: the map of an item a placement before carries the plain fields of. */
  #container(path: Path, kind: Kind, value: Value, fresh: boolean): void {
    switch (kind.kind) {
      case "text":
        if (typeof value !== "string") return Plan.#mismatch(kind);
        this.#insert(path, value);
        return;
      case "rich": {
        const text = Values.get(value, "text");
        const marks = Values.get(value, "marks");
        if (Values.object(value) === undefined || typeof text !== "string" || !Array.isArray(marks))
          return Plan.#mismatch(kind);
        const first = this.#insert(path, text);
        const length = scalars(text);
        for (const mark of marks) {
          const from = Plan.#offset(Values.get(mark, "from"));
          const to = Plan.#offset(Values.get(mark, "to"));
          const key = Values.get(mark, "key");
          if (from === undefined || to === undefined || to > length || typeof key !== "string")
            return Plan.#mismatch(kind);
          if (from >= to) continue;
          const range = {
            first: new Id(this.writer, first + from),
            last: new Id(this.writer, first + to - 1),
            frame: 0,
          };
          const edit = new MarkEdit(range, key, Values.get(mark, "value") ?? null);
          this.#push(path, { kind: "mark", edit });
        }
        return;
      }
      case "count":
        if (typeof value !== "number" || !Number.isSafeInteger(value)) return Plan.#mismatch(kind);
        if (value !== 0) this.#push(path, { kind: "keyed", edit: { kind: "count", value } });
        return;
      case "cell":
        // A field's own cell renders null unassigned; a nested one renders absent.
        if (path.length > 0 || value !== null)
          this.#push(path, { kind: "keyed", edit: { kind: "cell", value } });
        return;
      case "set": {
        if (!Array.isArray(value)) return Plan.#mismatch(kind);
        const added = new Set<string>();
        for (const member of value) {
          const key = Key.text(member);
          if (added.has(key)) continue;
          added.add(key);
          this.#push(path, { kind: "keyed", edit: { kind: "add", value: member } });
        }
        return;
      }
      case "map": {
        if (Values.object(value) === undefined) return Plan.#mismatch(kind);
        if (!fresh) {
          const assigned = Values.entries(Values.object(plain(kind, value)) ?? {}).sort(
            ([a], [b]) => Values.compare(a, b),
          );
          for (const [key, held] of assigned)
            this.#push(path, { kind: "keyed", edit: { kind: "assign", key, value: held } });
        }
        for (const [key, nested] of kind.fields) {
          const held = Values.get(value, key);
          if (held !== undefined) this.#container([...path, { key }], nested, held, fresh);
        }
        return;
      }
      case "list":
      case "tree":
        if (!Array.isArray(value)) return Plan.#mismatch(kind);
        this.#seq(path, kind, value);
        return;
      case "value":
        return;
    }
  }

  #seq(path: Path, kind: Kind & { readonly item: Kind }, items: readonly Value[]): void {
    const item = kind.item;
    const tree = kind.kind === "tree";
    const values = Schema.plain(kind);
    // Pre-order, each node with its children's places in `nodes`.
    const nodes: { readonly value: Value; readonly children: number[] }[] = [];
    const roots: number[] = [];
    const stack: [number[], readonly Value[], number][] = [[roots, items, 0]];
    for (let top = stack.pop(); top !== undefined; top = stack.pop()) {
      const [into, list, at] = top;
      const value = list[at];
      if (value === undefined) continue;
      stack.push([into, list, at + 1]);
      if (item.kind === "map" && Values.object(value) === undefined) return Plan.#mismatch(item);
      const children: number[] = [];
      into.push(nodes.length);
      nodes.push({ value, children });
      if (!tree) continue;
      const held = Values.get(value, "children");
      if (held !== undefined && !Array.isArray(held)) return Plan.#mismatch(kind);
      stack.push([children, Values.items(held), 0]);
    }
    const ids: Id[] = [];
    const id = (node: number): Id =>
      ids[node] ?? Plan.#invariant("a node placed before its parent");
    const place = (parent: Id | undefined, run: readonly number[]): void => {
      if (run.length === 0) return;
      const placed: Value[] = [];
      for (const [at, node] of run.entries()) {
        ids[node] = new Id(this.writer, this.#clock + at);
        const value = nodes[node]?.value ?? null;
        placed.push(values ? value : plain(item, value));
      }
      const edit: ListEdit = { kind: "place", parent, left: undefined, values: placed };
      this.#push(path, { kind: "list", edit }, run.length);
    };
    place(undefined, roots);
    if (tree) for (const [at, node] of nodes.entries()) place(id(at), node.children);
    if (values) return;
    for (const [at, node] of nodes.entries())
      this.#container([...path, { item: id(at) }], item, node.value, true);
  }

  static #invariant(this: void, message: string): never {
    throw new EmbeddedInvariantError(`reset: ${message}`);
  }

  /** `edit` as the `index`-th of its record: a mark's range is read after the edits before it. */
  static #framed(this: void, edit: Edit, index: number): Edit {
    const form = edit.form;
    if (form.kind !== "mark") return edit;
    const { range, key, value } = form.edit;
    const mark = new MarkEdit({ ...range, frame: index }, key, value);
    return new Edit(edit.path, { kind: "mark", edit: mark });
  }

  /**
   * The steps packed into records: each takes edits in order while its log row (`Logged`),
   * `recordCommands` and `arrayItems` ({@link Items}) hold them, measured as they are spelled in it, and the edit that ends it is
   * split where the room ends when it is a text's insert or a placement. An edit no record holds
   * alone is refused `limitExceeded`.
   */
  #pack(text: boolean): Planned[] {
    const out: Planned[] = [];
    const steps = this.#steps;
    let next = 0;
    let carried: Step | undefined;
    for (;;) {
      const start = carried ?? steps[next];
      if (start === undefined) return out;
      const edits: Edit[] = [];
      const ids = new Writers();
      let written = 0;
      let spared = 0;
      let grown = 0;
      let minted = 0;
      let items = 0;
      const fits = (
        bytes: number,
        kept: number,
        count: number,
        more: number,
        placed: number,
      ): boolean => {
        const all = Logged.prefix(count) + bytes;
        return (
          Logged.row(all, all - kept, more) <= LIMITS.documentBytes && placed <= LIMITS.arrayItems
        );
      };
      const take = (edit: Edit, size: number): void => {
        edits.push(edit);
        written += size;
        spared += Logged.spared(text, edit);
        grown += Logged.grown(edit);
        items += Logged.placed(edit);
        minted += edit.minted;
      };
      for (;;) {
        const step = carried ?? steps[next];
        if (step === undefined || edits.length === LIMITS.recordCommands) break;
        const edit = Plan.#framed(step.edit, edits.length);
        const size = Bytes.encode((bytes) => edit.write(bytes, ids)).length;
        const count = edits.length + 1;
        if (
          fits(
            written + size,
            spared + Logged.spared(text, edit),
            count,
            grown + Logged.grown(edit),
            items + Logged.placed(edit),
          )
        ) {
          take(edit, size);
          if (carried === undefined) next += 1;
          carried = undefined;
          continue;
        }
        const split = this.#split(step, edit, size, text, (bytes, kept, more, placed) =>
          fits(written + bytes, spared + kept, count, grown + more, items + placed),
        );
        if (split !== undefined) {
          take(split.head, split.size);
          if (carried === undefined) next += 1;
          carried = split.tail;
        } else if (edits.length === 0)
          throw new EmbeddedInadmissibleError("limitExceeded", {
            message: `a kept value holds an edit no record's write of a field holds within ${LIMITS.documentBytes} bytes as the log keeps it`,
          });
        break;
      }
      const changes = resolvedBytes(edits);
      const all = Logged.prefix(edits.length) + written;
      if (changes.length !== all || Logged.row(all, all - spared, grown) > LIMITS.documentBytes)
        Plan.#invariant("a planned write measured apart from its bytes");
      out.push({ changes, clock: start.first, minted });
    }
  }

  /**
   * The longest head of `step`'s edit (`edit`, spelled in `size` bytes) that `room` takes, and the
   * rest: a text's insert at a scalar, a placement at an item, its tail standing on the head's
   * last id. Nothing for any other edit, or when not even one scalar or item fits.
   */
  #split(
    step: Step,
    edit: Edit,
    size: number,
    text: boolean,
    room: (bytes: number, kept: number, grown: number, placed: number) => boolean,
  ): { readonly head: Edit; readonly size: number; readonly tail: Step } | undefined {
    const form = edit.form;
    if (form.kind === "text" && form.edit.kind === "insert") {
      const { left, first, text: whole } = form.edit;
      const total = encoder.encode(whole).length;
      const fixed = size - Logged.prefix(total) - total;
      let at = 0;
      let bytes = 0;
      let count = 0;
      while (at < whole.length) {
        const unit = whole.charCodeAt(at);
        const high = unit >= 0xd800 && unit <= 0xdbff && at + 1 < whole.length;
        const low = high ? whole.charCodeAt(at + 1) : 0;
        const width = !high
          ? Plan.#utf8(unit)
          : low >= 0xdc00 && low <= 0xdfff
            ? 4
            : 3 + Plan.#utf8(low);
        const held = Logged.prefix(bytes + width) + bytes + width;
        if (!room(fixed + held, text ? held - 1 : 0, 0, 0)) break;
        bytes += width;
        at += high ? 2 : 1;
        count += 1;
      }
      if (count === 0) return undefined;
      const head = new Edit(edit.path, {
        kind: "text",
        edit: { kind: "insert", left, first, text: whole.slice(0, at) },
      });
      const tail = new Edit(edit.path, {
        kind: "text",
        edit: {
          kind: "insert",
          left: new Id(this.writer, first.clock + count - 1),
          first: new Id(this.writer, first.clock + count),
          text: whole.slice(at),
        },
      });
      const held = Logged.prefix(bytes) + bytes;
      return { head, size: fixed + held, tail: { edit: tail, first: step.first + count } };
    }
    if (form.kind === "list" && form.edit.kind === "place") {
      const { parent, left, values } = form.edit;
      const sizes = values.map((value) => Bytes.encode((out) => out.value(value)).length);
      const fixed = size - Logged.prefix(values.length) - sizes.reduce((sum, at) => sum + at, 0);
      let count = 0;
      let bytes = 0;
      for (const width of sizes) {
        if (
          !room(
            fixed + Logged.prefix(count + 1) + bytes + width,
            0,
            Logged.items(count + 1),
            count + 1,
          )
        )
          break;
        bytes += width;
        count += 1;
      }
      if (count === 0 || count === values.length) return undefined;
      const head = new Edit(edit.path, {
        kind: "list",
        edit: { kind: "place", parent, left, values: values.slice(0, count) },
      });
      const tail = new Edit(edit.path, {
        kind: "list",
        edit: {
          kind: "place",
          parent,
          left: new Id(this.writer, step.first + count - 1),
          values: values.slice(count),
        },
      });
      return {
        head,
        size: fixed + Logged.prefix(count) + bytes,
        tail: { edit: tail, first: step.first + count },
      };
    }
    return undefined;
  }

  /** The UTF-8 bytes `TextEncoder` writes for a UTF-16 unit that is no surrogate pair's half. */
  static #utf8(this: void, unit: number): number {
    if (unit < 0x80) return 1;
    return unit < 0x800 ? 2 : 3;
  }
}

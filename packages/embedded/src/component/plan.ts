import { convexToJson, type Value } from "convex/values";

import {
  EmbeddedInadmissibleError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
} from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Writer as Bytes } from "../lib/writer";
import { plain } from "../sequence/diff";
import { Fits } from "../sequence/fits";
import { ID, Id, type Writer } from "../sequence/id";
import { Key } from "../sequence/key";
import { Logged } from "../sequence/logged";
import { type Path, resolvedBytes } from "../sequence/op";
import { type Kind, Schema } from "../sequence/schema";
import { Values } from "../sequence/values";
import { Writers } from "../sequence/v2/codec";
import { Field } from "../sequence/v2/field";
import { Key as Version, type Nodes, type Page } from "../sequence/v2/store";
import { Digest, Grammar } from "../sequence/digest";
import { LEAF } from "../sequence/v2/text";
import { DIGEST, Hashes, ViewPage } from "../sequence/v2/view";
import { Edit, type EditForm, type ListEdit, MarkEdit, scalars } from "../sequence/v2/ops";
import { Kept } from "./kept";
import { Texts } from "./sequenced/texts";
import type { Items } from "../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Planned as PlannedLaw,
  Undeclared,
  Unplaced,
  Work,
} from "../../../../docs/spec/sync/reset.md";

/** {@link PlannedLaw} */
export interface Planned {
  readonly changes: Uint8Array;
  readonly clock: number;
  readonly minted: number;
  readonly entries: number;
  readonly rendered: number;
  readonly edits: number;
  readonly levels: number;
  readonly height: number;
}

interface Empty {
  readonly bytes: number;
  readonly containers: number;
  readonly value: Value;
}

/** `,"_id":"…"`, `Id.text` of `ID` bytes. */
const ITEM = `,"_id":""`.length + Math.ceil((4 * ID) / 3);
/** `,"children":[]`: a node with none. */
const CHILDREN = `,"children":[]`.length;

class Written implements Nodes {
  bytes = 0;

  read(key: Version): Page {
    throw new EmbeddedInvariantError(`reset: an empty item read ${key.key}`);
  }

  held(): Page | undefined {
    return undefined;
  }

  write(page: Page): Version {
    this.bytes += page.encode().length;
    return new Version(page.position, 0);
  }

  retire(): void {}

  drop(): void {}
}

interface Placement {
  readonly at: Path;
  readonly item: Kind;
  readonly tree: boolean;
}

/** `alone`: the write's one scalar, item or unsplit edit, held whatever it takes ({@link Work}). */
interface Added {
  readonly entries: number;
  readonly rendered: number;
  readonly alone: boolean;
}

/** An edit of the plan and the clock of the first id it mints, or would mint. */
interface Step {
  readonly edit: Edit;
  readonly first: number;
}

const encoder = new TextEncoder();

/** {@link PlannedLaw}, {@link Items}, {@link Unplaced}, {@link Undeclared} */
export class Plan {
  readonly #steps: Step[] = [];
  #clock: number;

  readonly #empties = new Map<Kind, Empty>();
  readonly #hashes = new Hashes();

  private constructor(
    private readonly writer: Writer,
    private readonly kind: Kind,
    clock: number,
  ) {
    this.#clock = clock;
  }

  static of(this: void, value: Value, kind: Kind, writer: Writer, clock: number): Planned[] {
    Fits.check(kind, value);
    const plan = new Plan(writer, kind, clock);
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

  /** {@link PlannedLaw}: leaves as `ViewPage.entry` counts them. */
  #entries(edit: Edit, size: number): number {
    const form = edit.form;
    switch (form.kind) {
      case "text":
        return 2 * ViewPage.entry(ID, 0, 0);
      case "mark":
        return 2 * ViewPage.entry(size, size, size);
      case "keyed":
        return ViewPage.entry(size, size + DIGEST, size);
      case "list": {
        if (form.edit.kind !== "place") return 0;
        const path = Plan.#spelled(edit.path) + 1 + ID;
        const roots = this.#empty({ kind: "text" }).bytes;
        const placement = this.#placement(edit.path);
        let out = 2 * ViewPage.entry(path, path, roots);
        for (const value of form.edit.values) out += this.#entry(placement, value);
        return out;
      }
    }
  }

  /** {@link PlannedLaw}: a placed item's leaves, as {@link #entries} counts them. */
  #entry(placement: Placement, value: Value): number {
    const { at, item, tree } = placement;
    const data = Values.encode(value).length;
    let out = ViewPage.entry(
      ID,
      3 + ID + (tree ? 2 : 1) * DIGEST,
      item.kind === "value" ? data : 0,
    );
    if (item.kind === "value") return out;
    const path = Plan.#spelled(at) + 1 + ID;
    const empty = this.#empty(item);
    out += empty.bytes + 2 * empty.containers * path;
    for (const [key, held] of Values.entries(Values.object(value) ?? {})) {
      const name = 4 + Values.utf8(key).length;
      out += ViewPage.entry(name, 2 + name + DIGEST, Values.encode(held).length);
    }
    return out;
  }

  /** {@link PlannedLaw}: a placed item's share of its composite's rendered copy. */
  #shown(placement: Placement, value: Value): number {
    const { item, tree } = placement;
    if (item.kind === "value") return Plan.#json(value) + 1;
    const empty = Values.object(this.#empty(item).value) ?? {};
    const held = { ...empty, ...Values.object(value) };
    return Plan.#json(held) + ITEM + (tree ? CHILDREN : 0) + 1;
  }

  #placement(at: Path): Placement {
    const list = Schema.at(this.kind, at);
    const item = list === undefined ? undefined : Schema.item(list);
    if (item === undefined) return Plan.#invariant("a placement in no list");
    return { at, item, tree: list?.kind === "tree" };
  }

  static #json(this: void, value: Value): number {
    return Values.utf8(JSON.stringify(convexToJson(value))).length;
  }

  /** {@link PlannedLaw}: the levels of the keys `edit`'s leaves take, minting from `first`. */
  #levels(edit: Edit, first: number): number[] {
    const id = (clock: number): Uint8Array => new Id(this.writer, clock).bytes;
    const named = (key: string): Uint8Array => new Grammar().lp(encoder.encode(key)).bytes;
    const keys: Uint8Array[] = [];
    const form = edit.form;
    switch (form.kind) {
      case "text": {
        if (form.edit.kind !== "insert") break;
        const start = form.edit.first.clock;
        const end = start + edit.minted;
        keys.push(id(start));
        for (let clock = Math.ceil(start / LEAF) * LEAF; clock < end; clock += LEAF)
          if (clock !== start) keys.push(id(clock));
        break;
      }
      case "mark": {
        const name = encoder.encode(form.edit.key);
        const scalar = form.edit.range.first;
        keys.push(new Grammar().id(scalar).lp(name).bytes, new Grammar().lp(name).id(scalar).bytes);
        break;
      }
      case "keyed":
        if (form.edit.kind === "assign" || form.edit.kind === "unset")
          keys.push(named(form.edit.key));
        else if (form.edit.kind === "add") keys.push(Key.of(form.edit.value));
        break;
      case "list": {
        if (form.edit.kind !== "place") break;
        const list = Schema.at(this.kind, edit.path);
        const item = list === undefined ? undefined : Schema.item(list);
        if (item === undefined) return Plan.#invariant("a placement in no list");
        keys.push(...Field.filed(edit.path, form.edit.parent, new Id(this.writer, first)));
        const containers = Plan.#paths(item);
        const declared = item.kind === "map" ? item.fields.map(([key]) => key) : [];
        for (const [at, value] of form.edit.values.entries()) {
          const placed = new Id(this.writer, first + at);
          keys.push(placed.bytes);
          const members = new Set([...Object.keys(Values.object(value) ?? {}), ...declared]);
          for (const key of members) keys.push(named(key));
          for (const path of containers)
            keys.push(Field.entry([...edit.path, { item: placed }, ...path]));
        }
        break;
      }
    }
    return keys.map((key) => Digest.level(key, this.#hashes.hasher));
  }

  /** {@link PlannedLaw}: as `Field.json` spells it, a mark at the largest offsets. */
  #rendered(edit: Edit): number {
    const json = Plan.#json;
    const form = edit.form;
    switch (form.kind) {
      case "text":
        return form.edit.kind === "insert" ? json(form.edit.text) : 0;
      case "mark": {
        const { key, value } = form.edit;
        const far = Number.MAX_SAFE_INTEGER;
        return json({ from: far, to: far, key, value: value ?? null }) + 1;
      }
      case "keyed": {
        const keyed = form.edit;
        const last = edit.path.at(-1);
        const key =
          keyed.kind === "assign"
            ? json(keyed.key) + 1
            : keyed.kind === "cell" && last !== undefined && "key" in last
              ? json(last.key) + 1
              : 0;
        return "value" in keyed ? key + json(keyed.value) + 1 : 0;
      }
      case "list": {
        if (form.edit.kind !== "place") return 0;
        const placement = this.#placement(edit.path);
        let out = 0;
        for (const value of form.edit.values) out += this.#shown(placement, value);
        return out;
      }
    }
  }

  #empty(kind: Kind): Empty {
    const held = this.#empties.get(kind);
    if (held !== undefined) return held;
    const field = new Field(kind);
    const written = new Written();
    field.persist(written, new Hashes());
    const empty = {
      bytes: written.bytes,
      containers: Plan.#paths(kind).length,
      value: field.value(),
    };
    this.#empties.set(kind, empty);
    return empty;
  }

  /** The containers a value of `kind` holds, by their paths under it. */
  static #paths(this: void, kind: Kind): Path[] {
    if (kind.kind === "value") return [];
    if (kind.kind !== "map") return [[]];
    return [
      [],
      ...kind.fields.flatMap(([key, nested]) =>
        Plan.#paths(nested).map((path): Path => [{ key }, ...path]),
      ),
    ];
  }

  /** The most `path` takes spelled as a directory key: a count, and each step tagged. */
  static #spelled(this: void, path: Path): number {
    let out = 1;
    for (const step of path) {
      if ("item" in step) out += 1 + ID;
      else {
        const len = Values.utf8(step.key).length;
        out += 1 + Logged.prefix(len) + len;
      }
    }
    return out;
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

  /** {@link PlannedLaw}: an edit no record holds alone is refused `limitExceeded`. */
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
      let entries = 0;
      let rendered = 0;
      let levels = 0;
      let height = 0;
      const fits = (
        bytes: number,
        kept: number,
        count: number,
        more: number,
        placed: number,
        added: Added,
      ): boolean => {
        const all = Logged.prefix(count) + bytes;
        return (
          Logged.row(all, all - kept, more) <= LIMITS.documentBytes &&
          placed <= LIMITS.arrayItems &&
          (added.alone ||
            Kept.placed(all, rendered + added.rendered, entries + added.entries) <= Kept.ROOM)
        );
      };
      const take = (edit: Edit, size: number, first: number): void => {
        edits.push(edit);
        written += size;
        spared += Logged.spared(text, edit);
        grown += Logged.grown(edit);
        items += Logged.placed(edit);
        minted += edit.minted;
        entries += this.#entries(edit, size);
        if (!text) rendered += this.#rendered(edit);
        for (const level of this.#levels(edit, first)) {
          levels += level;
          height = Math.max(height, level);
        }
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
            {
              entries: this.#entries(edit, size),
              rendered: text ? 0 : this.#rendered(edit),
              alone: edits.length === 0 && edit.minted <= 1,
            },
          )
        ) {
          take(edit, size, step.first);
          if (carried === undefined) next += 1;
          carried = undefined;
          continue;
        }
        const split = this.#split(step, edit, size, text, (bytes, kept, more, placed, added) =>
          fits(written + bytes, spared + kept, count, grown + more, items + placed, {
            ...added,
            alone: edits.length === 0 && added.alone,
          }),
        );
        if (split !== undefined) {
          take(split.head, split.size, step.first);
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
      out.push({
        changes,
        clock: start.first,
        minted,
        entries,
        rendered,
        edits: edits.length,
        levels,
        height,
      });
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
    room: (bytes: number, kept: number, grown: number, placed: number, added: Added) => boolean,
  ): { readonly head: Edit; readonly size: number; readonly tail: Step } | undefined {
    const form = edit.form;
    if (form.kind === "text" && form.edit.kind === "insert") {
      const { left, first, text: whole } = form.edit;
      const total = encoder.encode(whole).length;
      const fixed = size - Logged.prefix(total) - total;
      const entries = this.#entries(edit, size);
      let at = 0;
      let bytes = 0;
      let json = 2;
      let count = 0;
      while (at < whole.length) {
        const unit = whole.charCodeAt(at);
        const high = unit >= 0xd800 && unit <= 0xdbff && at + 1 < whole.length;
        const low = high ? whole.charCodeAt(at + 1) : 0;
        const pair = high && low >= 0xdc00 && low <= 0xdfff;
        const width = !high ? Plan.#utf8(unit) : pair ? 4 : 3 + Plan.#utf8(low);
        const spelled = !high ? Plan.#escaped(unit) : pair ? 4 : 6 + Plan.#escaped(low);
        const held = Logged.prefix(bytes + width) + bytes + width;
        const added = { entries, rendered: text ? 0 : json + spelled, alone: count === 0 };
        if (!room(fixed + held, text ? held - 1 : 0, 0, 0, added)) break;
        bytes += width;
        json += spelled;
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
      const placement = this.#placement(edit.path);
      const path = Plan.#spelled(edit.path) + 1 + ID;
      let entries = 2 * ViewPage.entry(path, path, this.#empty({ kind: "text" }).bytes);
      let rendered = 0;
      let count = 0;
      let bytes = 0;
      for (const [at, width] of sizes.entries()) {
        const value = values[at] ?? null;
        const leaves = entries + this.#entry(placement, value);
        const shown = rendered + (text ? 0 : this.#shown(placement, value));
        if (
          !room(
            fixed + Logged.prefix(count + 1) + bytes + width,
            0,
            Logged.items(count + 1),
            count + 1,
            { entries: leaves, rendered: shown, alone: count === 0 },
          )
        )
          break;
        entries = leaves;
        rendered = shown;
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

  /** The bytes `JSON.stringify` spells a UTF-16 unit that is no surrogate pair's half in. */
  static #escaped(this: void, unit: number): number {
    if (unit === 0x22 || unit === 0x5c || (unit >= 0x08 && unit <= 0x0d && unit !== 0x0b)) return 2;
    if (unit < 0x20 || (unit >= 0xd800 && unit <= 0xdfff)) return 6;
    return Plan.#utf8(unit);
  }

  /** The UTF-8 bytes `TextEncoder` writes for a UTF-16 unit that is no surrogate pair's half. */
  static #utf8(this: void, unit: number): number {
    if (unit < 0x80) return 1;
    return unit < 0x800 ? 2 : 3;
  }
}

/**
 * One writer's branch of a field, sequence by sequence (protocol §1, §4.4): each text and each list
 * of a list or tree is a lane, the walker's log of its events. Another writer's entry is its
 * canonical ops, in seq order on the prefix before it; the writer's own entry is its record as
 * authored, at the base it stood on, then the sequencer's fixups at the merged frontier.
 * `integrate` folds a record into a state through those lanes, by visible rank, and applies the
 * laws a position cannot. `crates/kinds/src/lanes.rs` is the same, step for step.
 */
import { Scalar, type Writer } from "../proto/id";
import { type Edit as Event, editLength, Log } from "../log";
import { Events } from "../source";
import { PLACEHOLDER } from "../tree";
import { type Out, Walker } from "../walker";
import {
  type Canon,
  type Change,
  child,
  type Edit,
  minted,
  type Op,
  type Path,
  pathKey,
} from "./op";
import { Schema } from "./schema";
import { idKey, parentKey, sameId, type State, type Tag } from "./state";
import { invariant, type Value } from "./value";

/** What a lane's event inserts: a scalar and its character, or a placement of an item. */
export interface Atom {
  readonly id: Scalar;
  readonly ch: string;
}

/** A view's repair kept with the record authored on it. */
export interface Fix {
  readonly after: number;
  readonly path: Path;
  readonly parent: Scalar | undefined;
  readonly pos: number;
  readonly retract: boolean;
}

/** A replica's record as authored: what its own branch replays at its base. */
export interface Own {
  readonly counter: number;
  readonly base: number;
  readonly clock: number;
  readonly writer: Writer;
  readonly edits: readonly Edit[];
  readonly fixes: readonly Fix[];
}

/** A canonical entry as a branch reads it: its ops, and the record it merged as authored. */
export interface Row {
  readonly seq: number;
  readonly writer: Writer;
  readonly counter: number;
  readonly ops: readonly Canon[];
  readonly own: Own | undefined;
}

class Lane {
  readonly log = new Log<Atom>();
  readonly events = new Events(this.log);
  frontier: readonly number[] = [];
  readonly after: [number, readonly number[]][] = [];
  readonly own: [number | undefined, number, number][] = [];
  readonly ids = new Map<string, number>();
  walker: Walker | undefined;
  pinned: Map<string, number> | undefined;

  constructor(readonly root: number) {}

  push(parents: readonly number[], event: Event<Atom>): number {
    const start = this.log.history.next;
    if (event.kind === "insert")
      event.content.forEach((atom, offset) => this.ids.set(idKey(atom.id), start + offset));
    this.log.push(parents, event);
    return start + editLength(event) - 1;
  }

  atSeq(seq: number): readonly number[] {
    let low = 0;
    let high = this.after.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((this.after[middle] as [number, readonly number[]])[0] <= seq) low = middle + 1;
      else high = middle;
    }
    return low === 0 ? [] : (this.after[low - 1] as [number, readonly number[]])[1];
  }

  /** `canonical(base)` and the own records past it (through counter `upto`). */
  version(base: number, upto: number | undefined): number[] {
    const heads = [...this.atSeq(base)];
    for (const [seq, counter, last] of this.own)
      if ((seq === undefined || seq > base) && (upto === undefined || counter <= upto))
        heads.push(last);
    return this.log.history.dominators(heads);
  }

  join(last: number): void {
    this.frontier = this.log.history.dominators([...this.frontier, last]);
  }
}

interface Cursor {
  readonly base: number;
  readonly last: Map<string, number>;
  readonly edited: Set<string>;
}

const del = (pos: number, len: number): Event<Atom> => ({
  kind: "delete",
  pos,
  len,
  forward: true,
  content: [],
});

/** The lane events of one edit, in order: its lane's parent and the event. */
function events(
  edit: Edit,
  clock: { at: number },
  writer: Writer,
): [Scalar | undefined, Event<Atom>][] {
  const mint = (): Scalar => new Scalar(writer, clock.at++);
  const change = edit.change;
  switch (change.kind) {
    case "insert":
      return [
        [
          undefined,
          {
            kind: "insert",
            pos: change.rank,
            content: Array.from(change.text, (ch) => ({ id: mint(), ch })),
          },
        ],
      ];
    case "delete":
      return [[undefined, del(change.rank, change.len)]];
    case "place":
      return [
        [
          change.parent,
          {
            kind: "insert",
            pos: change.rank,
            content: change.values.map(() => ({ id: mint(), ch: "\0" })),
          },
        ],
      ];
    case "retract":
      return [[change.parent, del(change.rank, 1)]];
    case "move":
      return [
        [change.from, del(change.at, 1)],
        [change.to, { kind: "insert", pos: change.rank, content: [{ id: change.id, ch: "\0" }] }],
      ];
    default:
      return [];
  }
}

/** A canonical op's lane event, when it is one. */
function eventOf(canon: Canon): [Scalar | undefined, Event<Atom>] | undefined {
  const op = canon.op;
  switch (op.kind) {
    case "insert":
      return [
        undefined,
        {
          kind: "insert",
          pos: op.rank,
          content: Array.from(op.text, (ch, offset) => ({ id: op.first.add(offset), ch })),
        },
      ];
    case "delete":
      return [undefined, del(op.rank, op.len)];
    case "place":
      return [
        op.parent,
        { kind: "insert", pos: op.rank, content: op.items.map(([id]) => ({ id, ch: "\0" })) },
      ];
    case "unplace":
      return [op.parent, del(op.rank, op.len)];
    default:
      return undefined;
  }
}

/** What a record's moves and retractions leave for the sequencer to settle. */
interface Settle {
  readonly moved: [
    Path,
    Scalar,
    { parent: Scalar | undefined; before: Scalar | undefined } | undefined,
  ][];
  readonly placed: [Path, Scalar][];
  readonly retracted: [Path, Scalar][];
}

export class Lanes {
  readonly #lanes = new Map<string, Lane>();
  /** Events read into lanes, for the cost report. */
  events = 0;

  constructor(
    /** `canonical(floor − 1)`: every lane's placeholder. */
    private readonly pinned: State,
    private readonly writer: Writer,
  ) {}

  #key(path: Path, parent: Scalar | undefined): string {
    return `${pathKey(path)}/${parentKey(parent)}`;
  }

  #lane(path: Path, parent: Scalar | undefined): [Lane, string] {
    const key = this.#key(path, parent);
    let lane = this.#lanes.get(key);
    if (lane === undefined) this.#lanes.set(key, (lane = new Lane(this.pinned.len(path, parent))));
    return [lane, key];
  }

  /** Read a canonical entry into its lanes. */
  row(row: Row): void {
    const touched = new Set<string>();
    const own = row.own;
    if (own !== undefined && row.writer.hex === this.writer.hex) {
      const cursor: Cursor = { base: own.base, last: new Map(), edited: new Set() };
      for (const fix of own.fixes) this.#fixEvent(cursor, fix);
      const clock = { at: own.clock };
      for (const edit of own.edits)
        for (const [parent, event] of events(edit, clock, own.writer))
          this.#editEvent(cursor, edit.path, parent, event);
      for (const [key, last] of cursor.last) {
        const lane = this.#lanes.get(key);
        if (lane === undefined) continue;
        lane.join(last);
        lane.own.push([row.seq, own.counter, last]);
        touched.add(key);
      }
      for (const canon of row.ops) if (canon.fixup) touched.add(this.#chain(canon) ?? "");
    } else for (const canon of row.ops) touched.add(this.#chain(canon) ?? "");
    for (const key of touched) {
      const lane = this.#lanes.get(key);
      if (lane !== undefined) lane.after.push([row.seq, lane.frontier]);
    }
  }

  #chain(canon: Canon): string | undefined {
    const made = eventOf(canon);
    if (made === undefined) return undefined;
    this.events++;
    const [lane, key] = this.#lane(canon.path, made[0]);
    const last = lane.push(lane.frontier, made[1]);
    lane.frontier = [last];
    return key;
  }

  #fixEvent(cursor: Cursor, fix: Fix): [string, number] {
    this.events++;
    const [lane, key] = this.#lane(fix.path, fix.parent);
    const heads = lane.version(cursor.base, fix.after);
    const held = cursor.last.get(key);
    if (held !== undefined) heads.push(held);
    const last = lane.push(lane.log.history.dominators(heads), del(fix.pos, 1));
    cursor.last.set(key, last);
    return [key, last];
  }

  #editEvent(
    cursor: Cursor,
    path: Path,
    parent: Scalar | undefined,
    event: Event<Atom>,
  ): [string, number] {
    this.events++;
    const [lane, key] = this.#lane(path, parent);
    let parents: readonly number[];
    if (cursor.edited.has(key)) {
      const held = cursor.last.get(key);
      parents = held === undefined ? [] : [held];
    } else {
      const heads = lane.version(cursor.base, undefined);
      const held = cursor.last.get(key);
      if (held !== undefined) heads.push(held);
      parents = lane.log.history.dominators(heads);
    }
    const last = lane.push(parents, event);
    cursor.edited.add(key);
    cursor.last.set(key, last);
    return [key, last];
  }

  /** The lane's walker, replaying what it holds once, before a fold appends to it. */
  #ensure(key: string): void {
    const lane = this.#lanes.get(key);
    if (lane !== undefined && lane.walker === undefined)
      lane.walker = Walker.build(
        lane.events,
        lane.frontier,
        { root: lane.root },
        lane.frontier,
        [],
      );
  }

  #advance(key: string, last: number): Out<Atom>[] {
    const outs: Out<Atom>[] = [];
    const lane = this.#lanes.get(key);
    if (lane !== undefined) {
      lane.walker?.advance(lane.events, lane.frontier, [last], outs);
      lane.join(last);
    }
    return outs;
  }

  /**
   * Fold `own` into `z`, by visible rank: the head (`view` false, every op emitted with the
   * sequencer's fixups), or a view (the fixups it makes kept in `fixes`).
   */
  integrate(
    z: State,
    own: Own,
    order: number,
    view: boolean,
    mine: { readonly seq: number | undefined } | undefined,
    emit: Canon[],
    fixes: Fix[],
  ): void {
    const cursor: Cursor = { base: own.base, last: new Map(), edited: new Set() };
    let index = 0;
    const put = (canon: Canon): void => {
      z.apply(canon, [order, index] as Tag);
      index++;
      emit.push(canon);
    };
    for (const fix of own.fixes) {
      this.#lane(fix.path, fix.parent);
      this.#ensure(this.#key(fix.path, fix.parent));
      const [key, last] = this.#fixEvent(cursor, fix);
      for (const out of this.#advance(key, last))
        put(outcome(z, fix.path, fix.parent, out, fix.retract, new Map()));
    }
    const clock = { at: own.clock };
    const fresh = new Map<string, Value>();
    const settle: Settle = { moved: [], placed: [], retracted: [] };
    for (const edit of own.edits) {
      const path = edit.path;
      if (!holds(z, edit)) invariant("kinds: an edit names what the state does not hold");
      const change = edit.change;
      if (change.kind === "place")
        change.values.forEach((value, offset) => {
          const id = new Scalar(own.writer, clock.at + offset);
          fresh.set(idKey(id), value);
          settle.placed.push([path, id]);
        });
      else if (change.kind === "move") {
        const seq = z.seq(path);
        const placed = seq?.parent(change.id);
        let held: { parent: Scalar | undefined; before: Scalar | undefined } | undefined;
        if (seq !== undefined && placed !== undefined) {
          const list = seq.list(placed.parent);
          const at = list.findIndex((atom) => sameId(atom.id, change.id));
          if (at >= 0)
            held = { parent: placed.parent, before: at === 0 ? undefined : list[at - 1]?.id };
        }
        settle.moved.push([path, change.id, held]);
        settle.placed.push([path, change.id]);
      } else if (change.kind === "retract") settle.retracted.push([path, change.id]);
      const retract = change.kind === "retract";
      for (const [parent, event] of events(edit, clock, own.writer)) {
        this.#lane(path, parent);
        this.#ensure(this.#key(path, parent));
        const [key, last] = this.#editEvent(cursor, path, parent, event);
        for (const out of this.#advance(key, last))
          put(outcome(z, path, parent, out, retract, fresh));
      }
      this.#settleChange(z, path, change, put);
    }
    const take = (path: Path, id: Scalar, retract: boolean, keep: boolean): Op | undefined => {
      const seq = z.seq(path);
      if (seq === undefined) return undefined;
      let places = seq.places(id);
      if (keep) {
        let newest: [Scalar | undefined, number] | undefined;
        let best: Tag | undefined;
        for (const place of places) {
          const tag = (seq.list(place[0])[place[1]] as { tag: Tag }).tag;
          if (best === undefined || tag[0] > best[0] || (tag[0] === best[0] && tag[1] >= best[1])) {
            best = tag;
            newest = place;
          }
        }
        places = places.filter((place) => place !== newest);
      }
      const first = places[0];
      if (first === undefined) return undefined;
      return { kind: "unplace", parent: first[0], rank: first[1], len: 1, first: id, retract };
    };
    const wanted: [Path, Scalar, boolean, boolean][] = [];
    for (const [path, id] of settle.placed)
      if (z.retracted.has(idKey(id))) wanted.push([path, id, true, false]);
    for (const [path, id] of settle.retracted) wanted.push([path, id, true, false]);
    for (const [path, id] of settle.moved) wanted.push([path, id, false, true]);
    for (const [path, id, retract, keep] of wanted)
      for (
        let op = take(path, id, retract, keep);
        op !== undefined;
        op = take(path, id, retract, keep)
      )
        this.#repair(z, path, op, own.counter, view, put, fixes);
    if (!view)
      for (const [path, id, left] of settle.moved) {
        if (Schema.at(z.kind, path)?.kind !== "tree" || !cycles(z, path, id)) continue;
        const seq = z.seq(path);
        const placed = seq?.parent(id);
        if (seq === undefined || placed === undefined) continue;
        const at = Math.max(
          0,
          seq.list(placed.parent).findIndex((atom) => sameId(atom.id, id)),
        );
        this.#repair(
          z,
          path,
          { kind: "unplace", parent: placed.parent, rank: at, len: 1, first: id, retract: false },
          own.counter,
          view,
          put,
          fixes,
        );
        let back = left?.parent;
        const before = left?.before;
        if (back !== undefined && (sameId(back, id) || under(z, path, back, id))) back = undefined;
        let rank = 0;
        if (before !== undefined) {
          const found = (z.seq(path)?.list(back) ?? []).findIndex((atom) =>
            sameId(atom.id, before),
          );
          if (found >= 0) rank = found + 1;
        }
        this.#repair(
          z,
          path,
          {
            kind: "place",
            parent: back,
            rank,
            left: z.left(path, back, rank),
            items: [[id, undefined]],
          },
          own.counter,
          view,
          put,
          fixes,
        );
      }
    if (mine !== undefined)
      for (const [key, last] of cursor.last)
        this.#lanes.get(key)?.own.push([mine.seq, own.counter, last]);
  }

  /** A change that is no walker event: a mark's window, a map key, a member, a count, a cell. */
  #settleChange(z: State, path: Path, change: Change, put: (canon: Canon) => void): void {
    const canon = (op: Op): Canon => ({ path, op, fixup: false });
    switch (change.kind) {
      case "mark": {
        const key = this.#key(path, undefined);
        this.#lane(path, undefined);
        this.#ensure(key);
        const window = this.#window(key, path, change.first, change.last);
        if (window !== undefined && window[0] < window[1]) {
          const first = z.id(path, undefined, window[0]);
          const last = z.id(path, undefined, window[1] - 1);
          if (first === undefined || last === undefined)
            return invariant("kinds: a mark past the end");
          put(
            canon({
              kind: "mark",
              rank: window[0],
              len: window[1] - window[0],
              key: change.key,
              value: change.value,
              first,
              last,
            }),
          );
        }
        return;
      }
      case "assign":
        return put(canon({ kind: "assign", key: change.key, value: change.value }));
      case "unset":
        return put(canon({ kind: "unset", key: change.key }));
      case "add":
        return put(canon({ kind: "add", value: change.value }));
      case "remove":
        return put(canon({ kind: "remove", value: change.value }));
      case "count": {
        const held = z.get(path);
        return put(
          canon({ kind: "count", value: (held?.kind === "count" ? held.value : 0) + change.delta }),
        );
      }
      case "cell":
        return put(canon({ kind: "cell", value: change.value }));
      default:
        return;
    }
  }

  /** Apply one of the sequencer's repairs, and make it a walker event on its lane. */
  #repair(
    z: State,
    path: Path,
    op: Op,
    counter: number,
    view: boolean,
    put: (canon: Canon) => void,
    fixes: Fix[],
  ): void {
    const canon: Canon = { path, op, fixup: true };
    const made = eventOf(canon);
    if (made === undefined) return invariant("kinds: a repair that is no placement");
    if (op.kind === "unplace" && view)
      fixes.push({ after: counter, path, parent: made[0], pos: op.rank, retract: op.retract });
    put(canon);
    this.events++;
    const [lane, key] = this.#lane(path, made[0]);
    const last = lane.push(lane.frontier, made[1]);
    this.#advance(key, last);
  }

  /** A mark's window at the content the fold stands on, at visible ranks. */
  #window(key: string, path: Path, first: Scalar, last: Scalar): [number, number] | undefined {
    const lane = this.#lanes.get(key);
    if (lane === undefined) return undefined;
    const lookup = (id: Scalar): number | undefined => {
      const version = lane.ids.get(idKey(id));
      if (version !== undefined) return version;
      if (lane.pinned === undefined) {
        lane.pinned = new Map();
        this.pinned.text(path).forEach((char, at) => lane.pinned?.set(idKey(char.id), at));
      }
      const at = lane.pinned.get(idKey(id));
      return at === undefined ? undefined : PLACEHOLDER + at;
    };
    const from = lookup(first);
    const to = lookup(last);
    if (from === undefined || to === undefined || lane.walker === undefined) return undefined;
    const start = lane.walker.place(from);
    const end = lane.walker.place(to);
    if (start === undefined || end === undefined) return undefined;
    return [start[0], Math.max(start[0], end[0] + (end[1] ? 1 : 0))];
  }
}

/** A walker's output as the canonical op it is, its expected ids read from `z`. */
function outcome(
  z: State,
  path: Path,
  parent: Scalar | undefined,
  out: Out<Atom>,
  retract: boolean,
  fresh: ReadonlyMap<string, Value>,
): Canon {
  const text = z.get(path)?.kind === "text";
  let op: Op;
  if (out.kind === "insert") {
    const first = out.content[0]?.id;
    if (first === undefined) return invariant("kinds: an empty insert");
    op = text
      ? {
          kind: "insert",
          rank: out.pos,
          left: z.left(path, undefined, out.pos),
          first,
          text: out.content.map((atom) => atom.ch).join(""),
        }
      : {
          kind: "place",
          parent,
          rank: out.pos,
          left: z.left(path, parent, out.pos),
          items: out.content.map((atom) => [atom.id, fresh.get(idKey(atom.id))] as const),
        };
  } else {
    const first = z.id(path, parent, out.pos);
    if (first === undefined) return invariant("kinds: a delete past the end");
    op = text
      ? { kind: "delete", rank: out.pos, len: out.len, first }
      : { kind: "unplace", parent, rank: out.pos, len: out.len, first, retract };
  }
  return { path, op, fixup: false };
}

/** Whether `z` holds every container and item `edit` names. */
function holds(z: State, edit: Edit): boolean {
  const change = edit.change;
  const named = change.kind === "move" || change.kind === "retract" ? change.id : undefined;
  const parents =
    change.kind === "move"
      ? [change.from, change.to]
      : change.kind === "place" || change.kind === "retract"
        ? [change.parent]
        : [];
  return (
    z.get(edit.path) !== undefined &&
    (named === undefined || z.get(child(edit.path, { item: named })) !== undefined) &&
    parents.every(
      (parent) => parent === undefined || z.get(child(edit.path, { item: parent })) !== undefined,
    )
  );
}

/** Whether `node` is under `ancestor` in the tree at `path`. */
function under(z: State, path: Path, node: Scalar, ancestor: Scalar): boolean {
  const seq = z.seq(path);
  if (seq === undefined) return false;
  let at: Scalar | undefined = node;
  let steps = 0;
  while (at !== undefined) {
    if (sameId(at, ancestor)) return true;
    steps++;
    if (steps > seq.at.size + 1) return true;
    at = seq.parent(at)?.parent;
  }
  return false;
}

/** Whether `node`'s parent is the node itself or under it: the cycle its move closed. */
function cycles(z: State, path: Path, node: Scalar): boolean {
  const parent = z.seq(path)?.parent(node)?.parent;
  return parent !== undefined && under(z, path, parent, node);
}

/**
 * Fold a record authored on the content `z` holds, so its ranks are already `z`'s: what a push
 * does when no other writer's entry stands past its base (`B` is the head, protocol §4.2).
 */
export function direct(z: State, own: Own, order: number, emit: Canon[]): void {
  let index = 0;
  const clock = { at: own.clock };
  const apply = (path: Path, op: Op): void => {
    const canon: Canon = { path, op, fixup: false };
    z.apply(canon, [order, index] as Tag);
    index++;
    emit.push(canon);
  };
  const id = (path: Path, parent: Scalar | undefined, rank: number): Scalar =>
    z.id(path, parent, rank) ?? invariant("kinds: an edit past the end");
  for (const edit of own.edits) {
    const path = edit.path;
    const change = edit.change;
    switch (change.kind) {
      case "insert": {
        const first = new Scalar(own.writer, clock.at);
        clock.at += minted(edit);
        apply(path, {
          kind: "insert",
          rank: change.rank,
          left: z.left(path, undefined, change.rank),
          first,
          text: change.text,
        });
        break;
      }
      case "delete":
        apply(path, {
          kind: "delete",
          rank: change.rank,
          len: change.len,
          first: id(path, undefined, change.rank),
        });
        break;
      case "mark":
        apply(path, {
          kind: "mark",
          rank: change.from,
          len: change.to - change.from,
          key: change.key,
          value: change.value,
          first: id(path, undefined, change.from),
          last: id(path, undefined, change.to - 1),
        });
        break;
      case "place": {
        const first = new Scalar(own.writer, clock.at);
        clock.at += minted(edit);
        apply(path, {
          kind: "place",
          parent: change.parent,
          rank: change.rank,
          left: z.left(path, change.parent, change.rank),
          items: change.values.map((value, offset) => [first.add(offset), value] as const),
        });
        break;
      }
      case "retract":
        apply(path, {
          kind: "unplace",
          parent: change.parent,
          rank: change.rank,
          len: 1,
          first: change.id,
          retract: true,
        });
        break;
      case "move":
        apply(path, {
          kind: "unplace",
          parent: change.from,
          rank: change.at,
          len: 1,
          first: change.id,
          retract: false,
        });
        apply(path, {
          kind: "place",
          parent: change.to,
          rank: change.rank,
          left: z.left(path, change.to, change.rank),
          items: [[change.id, undefined]],
        });
        break;
      case "assign":
        apply(path, { kind: "assign", key: change.key, value: change.value });
        break;
      case "unset":
        apply(path, { kind: "unset", key: change.key });
        break;
      case "add":
        apply(path, { kind: "add", value: change.value });
        break;
      case "remove":
        apply(path, { kind: "remove", value: change.value });
        break;
      case "count": {
        const held = z.get(path);
        apply(path, {
          kind: "count",
          value: (held?.kind === "count" ? held.value : 0) + change.delta,
        });
        break;
      }
      case "cell":
        apply(path, { kind: "cell", value: change.value });
        break;
    }
  }
}

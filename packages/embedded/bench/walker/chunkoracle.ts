/**
 * The TypeScript half of the keyed register's parity with its Lean model
 * (`bench/merge/src/merge/chunk/oracle.rs` is the Rust half, the same harness; `lean/Oracle/Register.lean`
 * the oracle): each fixture sequence's records folded through the chunk core's keyed containers
 * in each commit order, in rank order over it, and in each device's arrival order, one line a
 * sequence. `plain` folds every record unframed and must differ from the oracle.
 *
 * A model name `[field, s…]` is the path of its segments' JSON spellings in `field`'s container:
 * one another name extends is a declared map, whose own value is its key `=`; one a sum reaches a
 * count; any other a plain key. A put assigns `[value, record]`; a take unsets the name's own
 * value, a strip the whole map, a sum counts. A name's floor is the greatest of its entry's and
 * of every strip's above it.
 */
import { readFileSync } from "node:fs";

import type { Value } from "convex/values";

import { compare } from "../../src/lib/compare";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Edit } from "../../src/sequence/chunk/edits";
import type { Bound, Chunks, Next } from "../../src/sequence/chunk/fold";
import { Fold } from "../../src/sequence/chunk/fold";
import type { Inc } from "../../src/sequence/chunk/key";
import { Keyeds } from "../../src/sequence/chunk/keyed";
import { KeyMaps } from "../../src/sequence/chunk/keymaps";
import type { Op } from "../../src/sequence/chunk/op";
import { PRINCIPAL, Rank } from "../../src/sequence/chunk/rank";
import { Rank as Order } from "../../src/sequence/room/rank";
import { Router } from "../../src/sequence/chunk/router";
import { Directory } from "../../src/sequence/chunk/shelves";
import { type Slot, Slots } from "../../src/sequence/chunk/slots";
import type { Kind } from "../../src/sequence/schema";

type Json = null | boolean | number | string | Json[] | { readonly [key: string]: Json };

const OWN = "=";
const SAFE = Number.MAX_SAFE_INTEGER;
const BOUND: Bound = { bytes: 96, chars: 4096, runs: Fold.RUNS };

const broken = (what: string): never => {
  throw new EmbeddedInvariantError(`chunk oracle: ${what}`);
};

const decodeJson = (input: unknown): Json => {
  if (input === null || typeof input === "boolean" || typeof input === "string") return input;
  if (typeof input === "number") return input;
  if (Array.isArray(input)) return input.map(decodeJson);
  if (typeof input === "object")
    return Object.fromEntries(
      Object.entries(input).map(([key, value]) => [key, decodeJson(value)]),
    );
  return broken("a fixture that is not JSON");
};

const list = (json: Json | undefined): readonly Json[] =>
  Array.isArray(json) ? json : broken("a list it lacks");

const field = (json: Json, key: string): Json | undefined =>
  json !== null && typeof json === "object" && !Array.isArray(json) ? json[key] : undefined;

const int = (json: Json | undefined): number =>
  typeof json === "number" && Number.isInteger(json) ? json : broken("an integer it lacks");

const value = (json: Json): Value => {
  if (typeof json === "number") return BigInt(int(json));
  if (Array.isArray(json)) return json.map(value);
  if (json === null || typeof json === "boolean" || typeof json === "string") return json;
  return broken("an object value");
};

const written = (held: Value): Json => {
  if (typeof held === "bigint") return Number(held);
  if (Array.isArray(held)) return held.map(written);
  if (held === null || typeof held === "boolean" || typeof held === "string") return held;
  return broken("a value the fixtures never write");
};

const padded = (spelled: string, length: number): Uint8Array => {
  const out = new Uint8Array(length);
  out.set(new TextEncoder().encode(spelled).subarray(0, length));
  return out;
};

const unpadded = (bytes: Uint8Array): string => {
  const end = bytes.indexOf(0);
  return new TextDecoder().decode(end < 0 ? bytes : bytes.subarray(0, end));
};

/** A trace's `(L, chain)` as a room rank: `L` its depth, the chain its author, high word its
 * account, so the room order compares them as `(L, chain)`. */
const ordered = (stamp: number, chain: number): Order =>
  new Order(
    { successions: 0, removals: 0 },
    BigInt(stamp),
    { account: Math.floor(chain / 2 ** 32), device: chain % 2 ** 32 },
    0,
    0,
  );

const greater = (a: Rank, b: Rank): boolean => {
  const order = Slots.order(a.principal, b.principal) || a.room.compare(b.room) || a.op - b.op;
  return order > 0;
};

/** A name as the model spells it: its field and segments, each as JSON text. */
interface Name {
  readonly field: string;
  readonly path: readonly string[];
  readonly key: string;
}

const decodeName = (json: Json | undefined): Name => {
  const [first, ...rest] = list(json);
  if (first === undefined) return broken("an empty name");
  return {
    field: JSON.stringify(first),
    path: rest.map((segment) => JSON.stringify(segment)),
    key: JSON.stringify([first, ...rest]),
  };
};

const named = (name: Name, path: readonly string[] = name.path): string =>
  JSON.stringify([name.field, ...path]);

/** A fixture sequence's names: the maps among them and the counts, each by its spelling. */
class Schema {
  readonly names = new Map<string, Name>();
  readonly maps = new Map<string, Name>();
  readonly counts = new Map<string, Name>();

  kind(field: string, prefix: readonly string[]): Kind {
    const fields = new Map<string, Kind>();
    for (const [set, names] of [
      ["map", this.maps],
      ["count", this.counts],
    ] as const)
      for (const name of names.values()) {
        const key = name.path.at(-1);
        if (
          name.field !== field ||
          key === undefined ||
          name.path.length !== prefix.length + 1 ||
          !prefix.every((segment, at) => name.path[at] === segment)
        )
          continue;
        fields.set(key, set === "map" ? this.kind(field, name.path) : { kind: "count" });
      }
    return { kind: "map", fields: [...fields].sort(([a], [b]) => compare(a, b)) };
  }

  /** The path a put or a take at `name` writes: a map's own value, or the name. */
  own(name: Name): readonly string[] {
    return this.maps.has(named(name)) ? [...name.path, OWN] : name.path;
  }
}

interface Record {
  readonly id: number;
  readonly rank: Rank | undefined;
  readonly stamp: number;
  readonly chain: number;
  readonly ops: readonly (readonly [string, Op])[];
}

class Store implements Chunks {
  readonly slotted = new Map<Inc, Slots>([[1, new Slots(1, [])]]);

  read(inc: Inc): never {
    return broken(`chunk ${inc}`);
  }

  slots(number: Inc): Slots {
    return (this.slotted.get(number) ?? broken(`keyed chunk ${number}`)).clone();
  }
}

/** One field's keyed container, each record one fold. */
class Container {
  directory = Directory.empty(1);
  readonly store = new Store();
  readonly next: Next = { inc: 1 };
  version = 1;

  constructor(readonly kind: Kind) {}

  fold(rank: Rank | undefined, ops: readonly Op[]): void {
    const fold = new Fold(
      "keyed",
      new Router([]),
      new KeyMaps(),
      this.store,
      undefined,
      this.directory.clone(),
      this.kind,
    );
    fold.ranked(rank);
    const refused = fold.record(ops, [0]);
    if (refused !== undefined) throw refused;
    const folded = fold.finish(BOUND, this.next, this.version);
    for (const slots of folded.slots) this.store.slotted.set(slots.number, slots);
    this.directory = folded.directory;
    this.version += 1;
  }

  slot(path: readonly string[]): Slot | undefined {
    const name = Keyeds.name(path);
    return this.store.slotted.get(this.directory.find(name))?.slot(name);
  }

  /** The greatest of the floor at `path` and every strip's above it. */
  floor(path: readonly string[]): Rank | undefined {
    const floors: Rank[] = [];
    for (let depth = 1; depth < path.length; depth++) {
      const slot = this.slot(path.slice(0, depth));
      if (slot?.strip === true && slot.floor !== undefined) floors.push(slot.floor);
    }
    const own = this.slot(path)?.floor;
    if (own !== undefined) floors.push(own);
    return floors.reduce<Rank | undefined>(
      (best, floor) => (best === undefined || greater(floor, best) ? floor : best),
      undefined,
    );
  }
}

class Sequence {
  readonly schema = new Schema();
  readonly records: Record[] = [];
  readonly orders: number[][];
  readonly devices: [string, number[]][];
  readonly name: Json;

  constructor(input: Json, plain: boolean) {
    this.name = field(input, "name") ?? null;
    const listed = list(field(input, "records"));
    for (const record of listed)
      for (const op of list(field(record, "ops"))) {
        const [kind, at] = list(op);
        const name = decodeName(at);
        for (let depth = 1; depth < name.path.length; depth++) {
          const path = name.path.slice(0, depth);
          this.schema.maps.set(named(name, path), { field: name.field, path, key: "" });
        }
        if (kind === "sum") this.schema.counts.set(named(name), name);
        this.schema.names.set(name.key, name);
      }
    for (const spelled of this.schema.counts.keys())
      if (this.schema.maps.has(spelled)) broken(`${spelled} is both summed and extended`);
    for (const record of listed) {
      const id = int(field(record, "id"));
      const stamp = int(field(record, "L"));
      const chain = int(field(record, "chain"));
      const principal = field(record, "principal");
      const rank =
        typeof principal === "string" && !plain && stamp < SAFE
          ? Rank.room(padded(principal, PRINCIPAL), ordered(stamp, chain))
          : undefined;
      const ops = list(field(record, "ops")).map((op): readonly [string, Op] => {
        const [kind, at, argument] = list(op);
        const name = decodeName(at);
        const [path, edit] = ((): readonly [readonly string[], Edit] => {
          switch (kind) {
            case "put":
              return [
                this.schema.own(name),
                { kind: "assign", value: [value(argument ?? null), BigInt(id)] },
              ];
            case "take":
              return [this.schema.own(name), { kind: "unset" }];
            case "strip":
              return [name.path, { kind: "unset" }];
            case "sum":
              return [name.path, { kind: "count", difference: int(argument) }];
            default:
              return broken(`an op ${JSON.stringify(kind)}`);
          }
        })();
        return [name.field, { kind: "keyed", path: [...path], edit, spans: [] }];
      });
      this.records.push({ id, rank, stamp, chain, ops });
    }
    this.orders = list(field(input, "orders")).map((order) => list(order).map(int));
    const devices = field(input, "devices") ?? {};
    this.devices =
      typeof devices === "object" && devices !== null && !Array.isArray(devices)
        ? Object.entries(devices).map(([device, order]) => [device, list(order).map(int)])
        : [];
  }

  select(order: readonly number[]): Record[] {
    return order.flatMap((id) => this.records.filter((record) => record.id === id));
  }

  state(records: readonly Record[]): Json {
    const containers = new Map<string, Container>();
    for (const record of records) {
      const fields = new Map<string, Op[]>();
      for (const [at, op] of record.ops) fields.set(at, [...(fields.get(at) ?? []), op]);
      for (const [at, ops] of fields) {
        let container = containers.get(at);
        if (container === undefined) {
          container = new Container(this.schema.kind(at, []));
          containers.set(at, container);
        }
        container.fold(record.rank, ops);
      }
    }
    const out: [string, Json][] = [];
    for (const name of this.schema.names.values()) {
      const container = containers.get(name.field);
      if (container === undefined) continue;
      const own = this.schema.own(name);
      const held = container.slot(own)?.value;
      const [shown, by]: [Json, Json] =
        held === undefined
          ? [null, null]
          : typeof held === "bigint"
            ? [Number(held), null]
            : Array.isArray(held) && held.length === 2 && typeof held[1] === "bigint"
              ? [written(held[0] ?? null), Number(held[1])]
              : broken("an entry that is not a put's pair");
      const floor = container.floor(own);
      if (shown === null && floor === undefined) continue;
      out.push([
        name.key,
        {
          by,
          floor:
            floor === undefined
              ? null
              : {
                  principal: unpadded(floor.principal),
                  rank: [
                    Number(floor.room.depth),
                    floor.room.author.account * 2 ** 32 + floor.room.author.device,
                    floor.op,
                  ],
                },
          value: shown,
        },
      ]);
    }
    return Object.fromEntries(out.sort(([a], [b]) => compare(a, b)));
  }

  get line(): Json {
    const orders = this.orders.map((order) => {
      const records = this.select(order);
      const ranked = [...records].sort((a, b) => a.stamp - b.stamp || a.chain - b.chain);
      return { commit: order, deployment: this.state(records), rank: this.state(ranked) };
    });
    const devices = Object.fromEntries(
      [...this.devices]
        .sort(([a], [b]) => compare(a, b))
        .map(([device, order]) => [device, this.state(this.select(order))]),
    );
    return { devices, name: this.name, orders };
  }
}

export class Oracle {
  /** `oracle <fixture> [plain]`: one line a sequence of the fixture. */
  static run(this: void, path: string, flag: string | undefined): boolean {
    if (flag !== undefined && flag !== "plain") return false;
    const parsed: unknown = JSON.parse(readFileSync(path, "utf8"));
    for (const input of list(decodeJson(parsed)))
      process.stdout.write(`${JSON.stringify(new Sequence(input, flag === "plain").line)}\n`);
    return true;
  }
}

/**
 * `roomed`: the deployment's half of a room ({@link Ranked}, {@link SupersededLaw}, {@link Audience},
 * {@link Projected}) over the component's own `Room` and `rooms` module, each act in a transaction of
 * its own over the oracle's store, the frames signed by real Ed25519 device keys the directory
 * lists. A unit's marks move only in the transaction that renders it: a frame its push admitted and
 * deferred stays undecided at the unit until its fold takes it, and a cell's source is its
 * renderer's reference. A record every write of which is a standing claimed cell is refused
 * `EMBEDDED_REJECTED` `superseded`; a mixed one commits, and a claimant that read the row claims
 * nothing; one that read only another field of the row claims the cell; a claim that stands for no
 * record, its claimant having read a claimed cell or been refused, passes to its writer's next
 * record that overwrites the cell blind; a claim goes at its record's refusal and at its replica's
 * retirement. A held field's fold takes its framed records' marks and
 * its last record's source, and every cell no frame made, a device's record or the deployment's own
 * mutation, takes a synthesized source of the reserved author one depth above what it replaced,
 * moving no mark. A frame the key the room's logs give its author did not sign, or naming
 * another record than the one pushing it, is refused; one whose writer's directory row a new key
 * replaced or a removal deleted is admitted. A late sealed write whose
 * envelope's sender handle names only another audience's filed sender records, or none, is refused
 * `moved`, from the envelope and the deployment's own records, never a device's word: a device
 * appends its sender record before any push that seals under it. A run again of a
 * room's rows carries their units whenever it runs, so a mark that moves where the rows do not
 * reaches the device; and a keyless `e.audience` table is a room table as a sealed one is. A
 * mutation's run counts every read of a room row its claims need. A member reads the home relays of the listed devices its audience seats among the keys
 * it names, and of no other key; a caller the audience does not name is refused ({@link Homes}).
 */
import { ConvexError, type ObjectType, v } from "convex/values";

import { Folder } from "../../src/component/chunked/fold";
import { Log } from "../../src/component/chunked/log";
import { Records } from "../../src/component/chunked/records";
import { ConvexStore, stored } from "../../src/component/chunked/store";
import { Keyrings } from "../../src/component/keyring";
import { homeValidator } from "../../src/component/listed";
import { Room } from "../../src/component/room";
import { internalMutation, type MutationCtx } from "../../src/component/server";
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { EmbeddedDefinitionError } from "../../src/lib/error";
import { Reader } from "../../src/lib/reader";
import { type Op, writeEntry, writePublic } from "../../src/lib/sealed";
import { Writer as Bytes } from "../../src/lib/writer";
import { Header } from "../../src/sequence/room/header";
import { Marks } from "../../src/sequence/room/marks";
import { Reference } from "../../src/sequence/room/reference";
import type { Scope } from "../../src/sequence/room/scope";
import type { Author, Era } from "../../src/sequence/room/rank";
import { Clones } from "../../src/server/clones";
import { Watched } from "../../src/server/watched";
import { Page } from "../../src/server/page";
import { defineEmbeddedSchema } from "../../src/schema/define";
import { Embedded, type Unit, type Written, writtenValidator } from "../../src/schema/embedded";
import { replicatedTable } from "../../src/schema/table";
import { e } from "../../src/schema/values";
import { Writer } from "../../src/sequence/writer";
import { Registry } from "./registry";
import { type Used, Versions } from "./store";
import type {
  Homes,
  Projected,
  Ranked,
  Superseded as SupersededLaw,
} from "../../../../docs/spec/sync/peers.yaml";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";

const ED25519 = { name: "Ed25519" } as const;
const ROOM = "s1";
/** The room's scope, its audience row's, which every frame here is made in. */
const SCOPE: Scope = { kind: "audience", audience: ROOM };
const ROOT = "aa".repeat(32);
/** Sender ids filed under the audience a row left and under the one it moved to. */
const LEFT = "11".repeat(32);
/** The audience whose members read each other's homes, and the relay one of them lists. */
const SEATED = "cc".repeat(32);
const RELAY = "https://relay.example.test/";
const CURRENT = "22".repeat(32);

const frameValidator = v.object({ room: v.string(), header: v.bytes(), signature: v.bytes() });
const cellValidator = v.object({ table: v.string(), rowId: v.string(), cell: v.string() });

/** One act of a room's deployment state, in a transaction of its own. */
const actArgs = {
  op: v.union(
    v.literal("render"),
    v.literal("admit"),
    v.literal("claim"),
    v.literal("blind"),
    v.literal("pass"),
    v.literal("supersede"),
    v.literal("moved"),
    v.literal("audience"),
    v.literal("synthesize"),
    v.literal("folded"),
    v.literal("hold"),
    v.literal("fold"),
    v.literal("release"),
    v.literal("claims"),
    v.literal("seated"),
    v.literal("logs"),
    v.literal("unlist"),
  ),
  writer: v.string(),
  counter: v.number(),
  frames: v.array(frameValidator),
  unit: v.optional(v.object({ table: v.string(), rowId: v.string(), unit: v.string() })),
  cells: v.array(cellValidator),
  read: v.array(v.string()),
  claimed: v.optional(v.object({ writer: v.string(), counter: v.number() })),
  root: v.optional(v.string()),
  hosted: v.optional(v.literal(true)),
  room: v.optional(v.string()),
  arrives: v.optional(v.boolean()),
  taken: v.optional(v.array(v.object({ writer: v.string(), counter: v.number() }))),
  seats: v.optional(
    v.array(v.object({ user: v.string(), root: v.string(), key: v.string(), member: v.boolean() })),
  ),
  logs: v.optional(
    v.array(
      v.object({
        root: v.string(),
        user: v.optional(v.string()),
        table: v.optional(v.string()),
        row: v.optional(v.string()),
        entries: v.array(v.bytes()),
      }),
    ),
  ),
};

async function acted(
  ctx: MutationCtx,
  args: ObjectType<typeof actArgs>,
  room: Room,
): Promise<number> {
  switch (args.op) {
    case "audience": {
      const left = await ctx.db.insert("keyrings", {
        root: "bb".repeat(32),
        table: "spaces",
        row: "s0",
        head: "",
        length: 0,
        generations: 0,
        status: { kind: "keyed", key: "k0" },
      });
      const current = await ctx.db.insert("keyrings", {
        root: ROOT,
        table: "spaces",
        row: ROOM,
        head: "",
        length: 0,
        generations: 0,
        status: { kind: "keyed", key: "k1" },
      });
      const bytes = new ArrayBuffer(0);
      await ctx.db.insert("senders", { keyring: left, key: "k0", sender: LEFT, bytes });
      await ctx.db.insert("senders", { keyring: current, key: "k1", sender: CURRENT, bytes });
      return 0;
    }
    case "seated": {
      const audience = await ctx.db.insert("keyrings", {
        root: args.root ?? "",
        table: "spaces",
        row: "s9",
        head: "",
        length: 0,
        generations: 0,
        status: { kind: "staged" },
      });
      let at = 0;
      for (const { user, root, key, member } of args.seats ?? []) {
        const account = await ctx.db.insert("keyrings", {
          root,
          user,
          head: "",
          length: 0,
          generations: 0,
          status: { kind: "staged" },
        });
        await ctx.db.insert("seats", { keyring: account, member: key, joined: true });
        if (!member) continue;
        await ctx.db.insert("entries", {
          keyring: audience,
          at,
          bytes: new ArrayBuffer(0),
          generations: 0,
          member: root,
        });
        at += 1;
      }
      return at;
    }
    case "logs":
      for (const { entries, ...named } of args.logs ?? []) {
        const last = entries.at(-1);
        const keyring = await ctx.db.insert("keyrings", {
          ...named,
          head:
            last === undefined
              ? ""
              : Hex.encode(new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(last)).finish()),
          length: entries.length,
          generations: 0,
          status: { kind: "staged" },
        });
        for (const [at, bytes] of entries.entries())
          await ctx.db.insert("entries", { keyring, at, bytes, generations: 0 });
      }
      return args.logs?.length ?? 0;
    case "unlist":
      for (const listed of await ctx.db
        .query("directory")
        .withIndex("by_writer", (q) => q.eq("writer", args.writer))
        .collect())
        await ctx.db.delete("directory", listed._id);
      return 0;
    case "moved":
      await room.moved([{ table: "spaces", row: ROOM, handle: args.root ?? "" }]);
      return 0;
    case "admit":
      return (await room.admit(args.writer, args.counter, args.frames)).length;
    case "render": {
      const [frame] = await room.admit(args.writer, args.counter, args.frames);
      if (frame === undefined || args.unit === undefined) return 0;
      await room.render(
        { ...args.unit, ...(args.room === undefined ? {} : { room: args.room }) },
        [
          {
            writer: args.writer,
            counter: args.counter,
            frame: { scope: SCOPE, reference: frame.reference, arrives: args.arrives === true },
          },
        ],
        args.cells.map(({ cell }) => cell),
      );
      return 1;
    }
    case "synthesize":
      if (args.unit === undefined) return 0;
      await room.render(
        args.unit,
        [args.hosted === true ? {} : { writer: args.writer, counter: args.counter }],
        args.cells.map(({ cell }) => cell),
      );
      return 1;
    case "folded":
      if (args.unit === undefined) return 0;
      await room.folded({ ...args.unit, name: args.unit.unit }, args.taken ?? [], ROOM);
      return 1;
    case "hold": {
      if (args.unit === undefined) return 0;
      const { table, rowId, unit: name } = args.unit;
      const field = `${table}|${rowId}|${name}`;
      const store = new ConvexStore(ctx);
      await new Log(store, store).write({
        writer: args.writer,
        rows: [
          {
            field,
            rowId,
            name,
            records: stored(
              new Records([{ counter: 1, record: args.counter, ops: [] }]).encode(args.writer),
            ),
            last: 1,
            seq: args.counter + 1,
            wake: "w",
          },
        ],
        forget: [],
      });
      return 1;
    }
    case "fold": {
      if (args.unit === undefined) return 0;
      const { table, rowId, unit: name } = args.unit;
      const field = `${table}|${rowId}|${name}`;
      const store = new ConvexStore(ctx);
      const asked: number[] = [];
      const folding = new Folder(store, {
        order: {
          ranks: async (writer, counters, named) => {
            asked.push(...counters);
            return await room.ranks(writer, counters, named);
          },
        },
        room: ROOM,
      });
      await folding.run({
        field,
        table,
        rowId,
        name,
        kind: { kind: "text" },
        value: "",
        rest: 0,
      });
      await room.folded({ table, rowId, name }, folding.taken, ROOM);
      return asked.length === 1 ? (asked[0] ?? 0) : -asked.length;
    }
    case "release":
      return await room.release(args.writer, args.counter);
    case "claims":
      return (
        await ctx.db
          .query("superseded")
          .withIndex("by_claimed", (q) => q.eq("claimed", args.writer))
          .collect()
      ).length;
    case "claim": {
      const [frame] = args.frames;
      if (frame === undefined || args.claimed === undefined) return 0;
      return await room.claim(
        { writer: args.writer, counter: args.counter },
        [{ ...args.claimed, frame, cells: args.cells }],
        new Set(args.cells.map((cell) => Room.cell(cell))),
        new Set(args.read),
      );
    }
    case "blind":
      return await room.claim(
        { writer: args.writer, counter: args.counter },
        [],
        new Set(args.cells.map((cell) => Room.cell(cell))),
        new Set(args.read),
      );
    case "pass": {
      const [frame] = args.frames;
      if (frame === undefined || args.claimed === undefined) return 0;
      await room.pass(args.writer, [{ ...args.claimed, frame, cells: args.cells }]);
      return 0;
    }
    case "supersede": {
      const frames = await room.admit(args.writer, args.counter, args.frames);
      await room.supersede(frames, args.cells, true);
      return 0;
    }
  }
}

/** docs/spec/sync/peers.yaml, Ranked */
const act = internalMutation({
  args: { ...actArgs, units: v.array(writtenValidator()) },
  returns: v.object({ answered: v.number(), units: v.array(writtenValidator()) }),
  handler: async (ctx, { units, ...args }) => {
    const room = new Room(ctx);
    const held = new Map<string, { table: string; rowId: string; units: Unit[] }>();
    for (const { table, rowId, unit } of units) {
      const key = `${table}\u0000${rowId}`;
      const row = held.get(key) ?? { table, rowId, units: [] };
      row.units.push(unit);
      held.set(key, row);
    }
    for (const { table, rowId, units: holds } of held.values()) room.holds(table, rowId, holds);
    const answered = await acted(ctx, args, room);
    return { answered, units: room.written };
  },
});

/** {@link Homes}: the component's read, as a transaction of its own whose cost the oracle counts. */
const homes = internalMutation({
  args: { principal: v.string(), root: v.string(), keys: v.array(v.string()) },
  returns: v.array(homeValidator()),
  handler: async (ctx, { principal, root, keys }) =>
    await new Keyrings(ctx).homes(principal, root, keys),
});

/** A device: its replica, writer, room author, directory key and Ed25519 key pair. */
interface Device {
  readonly replica: string;
  readonly principal: string;
  readonly key: string;
  readonly writer: string;
  readonly author: Author;
  readonly keys: CryptoKeyPair;
}

export class Roomed {
  readonly #registry: Registry;
  readonly lines: string[] = [];
  readonly costs: string[] = [];
  #held = true;
  #anchor: { length: number; log: Uint8Array } = { length: 1, log: new Uint8Array(32) };
  /** docs/spec/sync/peers.yaml, Ranked: the units the rows hold, as their reserved fields would. */
  readonly #units = new Map<string, Written>();

  constructor() {
    this.#registry = new Registry(new Versions());
    this.#registry.add("roomed:act", act);
    this.#registry.add("roomed:homes", homes);
  }

  /** A suite 2 public of its own for `key`, as a device publishes one beside its row. */
  static #public(this: void, key: string): ArrayBuffer {
    const bytes = new Uint8Array(1216);
    bytes.set(Hex.decode(key) ?? new Uint8Array(0));
    const out = new Bytes();
    writePublic(out, { suite: 2, key: bytes });
    return out.finish().slice().buffer;
  }

  async #device(replica: string, author: Author, principal: string): Promise<Device> {
    const keys = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const raw = new Uint8Array(await crypto.subtle.exportKey("raw", keys.publicKey));
    await this.#registry.mutation("directory:write", {
      principal,
      user: principal,
      key: Hex.encode(raw),
      replica,
      published: Roomed.#public(Hex.encode(raw)),
    });
    return {
      replica,
      principal,
      key: Hex.encode(raw),
      writer: Writer.replica(replica).hex,
      author,
      keys,
    };
  }

  /**
   * {@link Ranked}: the audience log of the room and each device's account log, as the component
   * holds them once appended: the audience's entry at an account's room place admits its account,
   * and the account's entry at a device's place seats its key. Frames anchor at its tip.
   */
  async #seat(devices: readonly Device[]): Promise<void> {
    const accounts = new Map<number, Device[]>();
    for (const device of devices)
      accounts.set(device.author.account, [...(accounts.get(device.author.account) ?? []), device]);
    const places = [...accounts.keys()].sort((x, y) => x - y);
    const root = (account: number) => new Uint8Array(32).fill(0x40 + account);
    const logs = [];
    let prev: Uint8Array = new Uint8Array(32);
    const audience: ArrayBuffer[] = [];
    for (const account of places) {
      const op: Op =
        audience.length === 0
          ? {
              op: "root",
              name: { kind: "audience", table: "teams", row: ROOM },
              member: { kind: "account", key: root(account) },
            }
          : { op: "add", member: { kind: "account", key: root(account) }, via: [] };
      const entry = Roomed.#entry(prev, op, true);
      audience.push(entry);
      prev = Roomed.#digest(entry);
      const seated = (accounts.get(account) ?? []).sort(
        (x, y) => x.author.device - y.author.device,
      );
      const entries: ArrayBuffer[] = [];
      let tip: Uint8Array = new Uint8Array(32);
      for (const device of seated) {
        const key = Hex.decode(device.key) ?? new Uint8Array(32);
        const op: Op =
          entries.length === 0
            ? {
                op: "root",
                name: { kind: "account", user: device.principal },
                member: { kind: "device", key },
              }
            : { op: "add", member: { kind: "device", key }, via: [] };
        const entry = Roomed.#entry(tip, op, false);
        entries.push(entry);
        tip = Roomed.#digest(entry);
      }
      logs.push({ root: Hex.encode(root(account)), user: seated[0]?.principal, entries });
    }
    logs.push({
      root: Hex.encode(new Uint8Array(32).fill(0x3f)),
      table: "teams",
      row: ROOM,
      entries: audience,
    });
    this.#anchor = { length: audience.length, log: prev };
    await this.#act({ op: "logs", writer: "", counter: 0, logs });
  }

  static #entry(prev: Uint8Array, op: Op, audience: boolean): ArrayBuffer {
    return Bytes.encode((out) =>
      writeEntry(out, {
        body: {
          suite: 2,
          prev,
          signer: new Uint8Array(32),
          ...(audience ? { anchor: { length: 1, tip: new Uint8Array(32) } } : {}),
          op,
        },
        signature: new Uint8Array(64),
      }),
    ).slice().buffer;
  }

  static #digest(this: void, entry: ArrayBuffer): Uint8Array {
    return new Hasher(Domain.SEAL_ENTRY).fixed(new Uint8Array(entry)).finish();
  }

  /** `device`'s frame at `turn` of the record `counter`, its header naming `named`'s author,
   * writer and era where given, signed by `device`. */
  async #frame(
    device: Device,
    turn: number,
    counter: number,
    named: { author?: Author; writer?: string; era?: Era } = {},
  ) {
    const header = new Header(
      named.author ?? device.author,
      turn,
      this.#anchor.length,
      this.#anchor.log,
      named.era ?? { successions: 0, removals: 0 },
      new Uint8Array(32).fill(turn),
      Hex.decode(named.writer ?? device.writer) ?? new Uint8Array(17),
      BigInt(counter),
      new Uint8Array(32),
      [],
      [],
      new Uint8Array(32),
    ).encode();
    const digest = Room.digest(ROOM, header);
    const signature = await crypto.subtle.sign(ED25519, device.keys.privateKey, digest.slice());
    return { room: ROOM, header: header.slice().buffer, signature };
  }

  async #act(args: Record<string, unknown>): Promise<string> {
    try {
      const answered: unknown = await this.#registry.mutation("roomed:act", {
        frames: [],
        cells: [],
        read: [],
        ...args,
        units: [...this.#units.values()],
      });
      const units: unknown = Reflect.get(Object(answered), "units");
      for (const written of Array.isArray(units) ? units : []) {
        const decoded = Roomed.#written(written);
        if (decoded !== undefined)
          this.#units.set(
            `${decoded.table}\u0000${decoded.rowId}\u0000${decoded.unit.unit}`,
            decoded,
          );
      }
      return `ok ${String(Reflect.get(Object(answered), "answered"))}`;
    } catch (error) {
      if (!(error instanceof ConvexError)) throw error;
      const data: unknown = error.data;
      return `${String(Reflect.get(Object(data), "code"))} ${String(Reflect.get(Object(data), "reason"))}`;
    }
  }

  #cost(op: string): void {
    const used: Used | undefined = this.#registry.used;
    if (used !== undefined)
      this.costs.push(
        `roomed cost ${op}: ${used.documentsRead} read, ${used.documentsWritten} written, ${used.databaseQueries} ranges`,
      );
  }

  #rows(table: string, rowId: string): { units: Unit[] }[] {
    return [
      {
        units: [...this.#units.values()].flatMap((written) =>
          written.table === table && written.rowId === rowId ? [written.unit] : [],
        ),
      },
    ];
  }

  static #written(this: void, value: unknown): Written | undefined {
    const table: unknown = Reflect.get(Object(value), "table");
    const rowId: unknown = Reflect.get(Object(value), "rowId");
    const unit: unknown = Reflect.get(Object(value), "unit");
    const [held] = Embedded.decode({ embedded: { units: [unit] } }).units;
    return typeof table === "string" && typeof rowId === "string" && held !== undefined
      ? { table, rowId, unit: held }
      : undefined;
  }

  async #marks(table: string, rowId: string, unit: string): Promise<Marks | undefined> {
    const rows = this.#rows(table, rowId);
    if (!Array.isArray(rows)) return undefined;
    for (const row of rows) {
      const units: unknown = Reflect.get(Object(row), "units");
      if (!Array.isArray(units)) continue;
      for (const held of units) {
        const marks: unknown = Reflect.get(Object(held), "marks");
        if (Reflect.get(Object(held), "unit") === unit && marks instanceof ArrayBuffer)
          return Marks.decode(new Reader(new Uint8Array(marks)));
      }
    }
    return undefined;
  }

  /** The turn of the arrival the row's plain unit states as its epoch, -1 for none. */
  async #epoch(table: string, rowId: string): Promise<number> {
    const rows = this.#rows(table, rowId);
    if (!Array.isArray(rows)) return -1;
    for (const row of rows) {
      const units: unknown = Reflect.get(Object(row), "units");
      if (!Array.isArray(units)) continue;
      for (const held of units) {
        const epoch: unknown = Reflect.get(Object(held), "epoch");
        if (Reflect.get(Object(held), "unit") === "" && epoch instanceof ArrayBuffer)
          return Reference.decode(new Reader(new Uint8Array(epoch))).turn;
      }
    }
    return -1;
  }

  async #source(table: string, rowId: string, unit: string, cell: string): Promise<number> {
    const rows = this.#rows(table, rowId);
    if (!Array.isArray(rows)) return -1;
    for (const row of rows) {
      const units: unknown = Reflect.get(Object(row), "units");
      if (!Array.isArray(units)) continue;
      for (const held of units) {
        if (Reflect.get(Object(held), "unit") !== unit) continue;
        const sources: unknown = Reflect.get(Object(held), "sources");
        const cells: unknown = Reflect.get(Object(held), "cells");
        if (!(sources instanceof ArrayBuffer) || !Array.isArray(cells)) continue;
        const input = new Reader(new Uint8Array(sources));
        const references = Array.from({ length: input.count() }, () => Reference.decode(input));
        for (const named of cells)
          if (Reflect.get(Object(named), "cell") === cell) {
            const at: unknown = Reflect.get(Object(named), "source");
            return typeof at === "number" ? (references[at]?.turn ?? -1) : -1;
          }
      }
    }
    return -1;
  }

  /** The reference a unit's cell names as its source. */
  async #reference(
    table: string,
    rowId: string,
    unit: string,
    cell: string,
  ): Promise<Reference | undefined> {
    const rows = this.#rows(table, rowId);
    if (!Array.isArray(rows)) return undefined;
    for (const row of rows) {
      const units: unknown = Reflect.get(Object(row), "units");
      if (!Array.isArray(units)) continue;
      for (const held of units) {
        if (Reflect.get(Object(held), "unit") !== unit) continue;
        const sources: unknown = Reflect.get(Object(held), "sources");
        const cells: unknown = Reflect.get(Object(held), "cells");
        if (!(sources instanceof ArrayBuffer) || !Array.isArray(cells)) continue;
        const input = new Reader(new Uint8Array(sources));
        const references = Array.from({ length: input.count() }, () => Reference.decode(input));
        for (const named of cells)
          if (Reflect.get(Object(named), "cell") === cell) {
            const at: unknown = Reflect.get(Object(named), "source");
            return typeof at === "number" ? references[at] : undefined;
          }
      }
    }
    return undefined;
  }

  /** A reference as a step reads it: author, turn, depth. */
  static #named(reference: Reference | undefined): string {
    return reference === undefined
      ? "none"
      : `${reference.author.account}.${reference.author.device}@${reference.turn} depth ${reference.depth}`;
  }

  /** {@link Ranked}: a held field's fold takes its marks and its cell's source, as a push's render
   * does: each framed record's author decided at the unit, the cell's source its last record's. */
  async #holds(a: Device, r: Device): Promise<void> {
    const unit = { table: "notes", rowId: "n1", unit: "items" };
    await this.#act({
      op: "admit",
      writer: a.writer,
      counter: 9,
      frames: [await this.#frame(a, 11, 9)],
    });
    await this.#act({
      op: "folded",
      writer: a.writer,
      counter: 0,
      unit,
      taken: [
        { writer: r.writer, counter: 99 },
        { writer: a.writer, counter: 9 },
      ],
    });
    this.#cost("held fold");
    const marks = await this.#marks(unit.table, unit.rowId, unit.unit);
    this.#expect(
      "a held fold decides its framed record",
      marks?.decides(SCOPE, a.author, 11),
      true,
    );
    this.#expect(
      "a held fold's cell names its last record's frame",
      Roomed.#named(await this.#reference(unit.table, unit.rowId, unit.unit, unit.unit)),
      "1.1@11 depth 1",
    );
    await this.#act({
      op: "folded",
      writer: a.writer,
      counter: 0,
      unit,
      taken: [{ writer: r.writer, counter: 99 }],
    });
    this.#expect(
      "a held fold of a record no frame made names its synthesized source",
      Roomed.#named(await this.#reference(unit.table, unit.rowId, unit.unit, unit.unit)),
      "0.0@99 depth 2",
    );
    this.#expect(
      "the held unit's mark stays",
      (await this.#marks(unit.table, unit.rowId, unit.unit))?.decides(SCOPE, a.author, 11),
      true,
    );
  }

  /** {@link Ranked}: a held record's fold ranks and decides it by its own mutation's frame, which
   * `roomRecords` files under the mutation's counter, never the field's own count of its records. */
  async #mutation(a: Device): Promise<void> {
    const unit = { table: "notes", rowId: "n3", unit: "body" };
    const writer = `03${"e4".repeat(16)}`;
    await this.#act({
      op: "admit",
      writer,
      counter: 9,
      frames: [await this.#frame(a, 13, 9, { writer })],
    });
    this.#expect(
      "a held record's fold asks the rank of its own mutation",
      `${await this.#act({ op: "hold", writer, counter: 9, unit })}, ${await this.#act({ op: "fold", writer, counter: 9, unit })}`,
      "ok 1, ok 9",
    );
    this.#expect(
      "a held record's fold decides its own mutation's frame",
      (await this.#marks(unit.table, unit.rowId, unit.unit))?.decides(SCOPE, a.author, 13),
      true,
    );
  }

  /** {@link Ranked}: every cell has a source: a record no frame made, and the deployment's own
   * mutation, take synthesized ones of the reserved author, each one depth above what it replaced,
   * moving no mark. */
  async #synthesized(a: Device): Promise<void> {
    const unit = { table: "notes", rowId: "n2", unit: "" };
    const cells = [{ table: "notes", rowId: "n2", cell: "title" }];
    await this.#act({ op: "synthesize", writer: a.writer, counter: 7, unit, cells });
    this.#cost("synthesize");
    this.#expect(
      "a record no frame made names its synthesized source",
      Roomed.#named(await this.#reference("notes", "n2", "", "title")),
      "0.0@7 depth 1",
    );
    await this.#act({ op: "synthesize", writer: a.writer, counter: 8, unit, cells });
    this.#expect(
      "a second one stands one depth above the source it replaced",
      Roomed.#named(await this.#reference("notes", "n2", "", "title")),
      "0.0@8 depth 2",
    );
    await this.#act({ op: "synthesize", writer: "", counter: 0, unit, cells, hosted: true });
    const first = await this.#reference("notes", "n2", "", "title");
    await this.#act({ op: "synthesize", writer: "", counter: 0, unit, cells, hosted: true });
    const second = await this.#reference("notes", "n2", "", "title");
    this.#expect(
      "the deployment's own writes name sources apart",
      `${Roomed.#named(first)}, ${Roomed.#named(second)}, ${
        first !== undefined &&
        second !== undefined &&
        Hex.encode(first.digest) !== Hex.encode(second.digest)
      }`,
      "0.0@0 depth 3, 0.0@0 depth 4, true",
    );
    this.#expect(
      "a synthesized source moves no mark",
      (await this.#marks("notes", "n2", ""))?.decides(SCOPE, a.author, 0) ?? false,
      false,
    );
  }

  /** A schema's analysis: `defined`, or `refused` by its definition error. */
  #defined(tables: Parameters<typeof defineEmbeddedSchema>[0]): string {
    try {
      return defineEmbeddedSchema(tables).analysis === undefined ? "unanalyzed" : "defined";
    } catch (error) {
      return error instanceof EmbeddedDefinitionError ? "refused" : String(error);
    }
  }

  #expect(step: string, seen: unknown, wanted: unknown): void {
    const held = seen === wanted;
    this.#held &&= held;
    this.lines.push(`roomed ${step}: ${String(seen)}${held ? "" : `, wanted ${String(wanted)}`}`);
  }

  async check(): Promise<boolean> {
    const a = await this.#device("a1".repeat(16), { account: 1, device: 1 }, "alice");
    const r = await this.#device("b2".repeat(16), { account: 2, device: 1 }, "bob");
    const z = await this.#device("c3".repeat(16), { account: 3, device: 1 }, "carol");
    await this.#seat([a, r, z]);
    const row = { table: "notes", rowId: "n1" };

    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 1,
      frames: [await this.#frame(a, 5, 1)],
      unit: { ...row, unit: "" },
      cells: [{ ...row, cell: "title" }],
    });
    this.#cost("render");
    const plain = await this.#marks(row.table, row.rowId, "");
    this.#expect("a rendered frame decided at its unit", plain?.decides(SCOPE, a.author, 5), true);
    this.#expect("the next turn undecided", plain?.decides(SCOPE, a.author, 6), false);
    this.#expect(
      "its cell's source names its turn",
      await this.#source(row.table, row.rowId, "", "title"),
      5,
    );

    this.#expect(
      "a deferred +1 admitted",
      await this.#act({
        op: "admit",
        writer: a.writer,
        counter: 2,
        frames: [await this.#frame(a, 6, 2)],
      }),
      "ok 1",
    );
    this.#cost("admit");
    const unfolded = await this.#marks(row.table, row.rowId, "count");
    this.#expect(
      "the deferred +1 undecided before its fold",
      unfolded?.decides(SCOPE, a.author, 6) ?? false,
      false,
    );
    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 2,
      frames: [await this.#frame(a, 6, 2)],
      unit: { ...row, unit: "count" },
      cells: [{ ...row, cell: "count" }],
    });
    const folded = await this.#marks(row.table, row.rowId, "count");
    this.#expect(
      "the deferred +1 decided by its fold's mark",
      folded?.decides(SCOPE, a.author, 6),
      true,
    );
    this.#expect(
      "the plain unit's mark unmoved by the fold",
      (await this.#marks(row.table, row.rowId, ""))?.decides(SCOPE, a.author, 6),
      false,
    );

    const moved = { table: "notes", rowId: "n9" };
    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 40,
      frames: [await this.#frame(a, 40, 40)],
      unit: { ...moved, unit: "" },
      cells: [{ ...moved, cell: "title" }],
      room: ROOM,
      arrives: true,
    });
    this.#expect(
      "a unit's first render, an arrival, states the arrival as the row's epoch",
      await this.#epoch(moved.table, moved.rowId),
      40,
    );
    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 41,
      frames: [await this.#frame(a, 41, 41)],
      unit: { ...moved, unit: "" },
      cells: [{ ...moved, cell: "title" }],
      room: CURRENT,
    });
    this.#expect(
      "an edit in another room after a move no frame made states no epoch",
      await this.#epoch(moved.table, moved.rowId),
      -1,
    );
    const inserted = { table: "notes", rowId: "n8" };
    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 42,
      frames: [await this.#frame(a, 42, 42)],
      unit: { ...inserted, unit: "" },
      cells: [{ ...inserted, cell: "title" }],
      room: ROOM,
      arrives: false,
    });
    this.#expect(
      "an insert's first render states no epoch",
      await this.#epoch(inserted.table, inserted.rowId),
      -1,
    );

    const forged = await this.#frame(a, 7, 3);
    const wrong = await this.#frame(r, 7, 3);
    this.#expect(
      "a frame signed by another device's key",
      await this.#act({
        op: "admit",
        writer: a.writer,
        counter: 3,
        frames: [{ ...forged, signature: wrong.signature }],
      }),
      "EMBEDDED_INVALID_ARGUMENT undefined",
    );

    for (const era of [
      { successions: 1, removals: 0 },
      { successions: 0, removals: 2 },
    ])
      this.#expect(
        `a frame whose era the log refutes (${era.successions}, ${era.removals})`,
        await this.#act({
          op: "admit",
          writer: a.writer,
          counter: 3,
          frames: [await this.#frame(a, 7, 3, { era })],
        }),
        "EMBEDDED_INVALID_ARGUMENT undefined",
      );

    const late = await this.#frame(a, 8, 4);
    const title = { ...row, cell: "title" };
    this.#expect(
      "a blind overwrite's claim of the late record stands",
      await this.#act({
        op: "claim",
        writer: r.writer,
        counter: 1,
        frames: [late],
        claimed: { writer: a.writer, counter: 4 },
        cells: [title],
      }),
      "ok 1",
    );
    this.#cost("claim");
    this.#expect(
      "a claim whose writer and counter its signed header does not state claims nothing",
      await this.#act({
        op: "claim",
        writer: r.writer,
        counter: 7,
        frames: [late],
        claimed: { writer: a.writer, counter: 7 },
        cells: [title],
      }),
      "ok 0",
    );
    this.#expect(
      "a claimant that read the claimed cell claims nothing",
      await this.#act({
        op: "claim",
        writer: z.writer,
        counter: 2,
        frames: [late],
        claimed: { writer: a.writer, counter: 4 },
        cells: [{ ...row, cell: "body" }],
        read: [`${row.table}\u0000${row.rowId}\u0000body`],
      }),
      "ok 0",
    );
    const apart = await this.#frame(a, 10, 6);
    this.#expect(
      "a claimant that read only another field of the row claims the cell",
      await this.#act({
        op: "claim",
        writer: r.writer,
        counter: 6,
        frames: [apart],
        claimed: { writer: a.writer, counter: 6 },
        cells: [{ ...row, cell: "body" }],
        read: [`${row.table}\u0000${row.rowId}\u0000title`],
      }),
      "ok 1",
    );
    this.#expect(
      "a refused record's claims go at its verdict",
      await this.#act({ op: "release", writer: a.writer, counter: 6 }),
      "ok 1",
    );
    this.#cost("release");
    this.#expect(
      "a record writing a cell no claim stands on commits",
      await this.#act({
        op: "supersede",
        writer: a.writer,
        counter: 4,
        frames: [late],
        cells: [title, { ...row, cell: "body" }],
      }),
      "ok 0",
    );
    this.#cost("supersede committed");
    const later = await this.#frame(a, 9, 5);
    await this.#act({
      op: "claim",
      writer: r.writer,
      counter: 3,
      frames: [later],
      claimed: { writer: a.writer, counter: 5 },
      cells: [title],
    });
    this.#expect(
      "the late record, every write a standing claimed cell",
      await this.#act({
        op: "supersede",
        writer: a.writer,
        counter: 5,
        frames: [later],
        cells: [title],
      }),
      "EMBEDDED_REJECTED superseded",
    );

    const passing = await this.#frame(a, 11, 7);
    this.#expect(
      "a claimant that read the claimed cell passes its claim on",
      await this.#act({
        op: "claim",
        writer: r.writer,
        counter: 8,
        frames: [passing],
        claimed: { writer: a.writer, counter: 7 },
        cells: [title],
        read: [`${row.table}\u0000${row.rowId}\u0000title`],
      }),
      "ok 0",
    );
    this.#expect(
      "its writer's next record that overwrites the cell blind takes the claim",
      await this.#act({ op: "blind", writer: r.writer, counter: 9, cells: [title] }),
      "ok 1",
    );
    this.#cost("claim passed");
    this.#expect(
      "the record that claim names, every write a standing claimed cell",
      await this.#act({
        op: "supersede",
        writer: a.writer,
        counter: 7,
        frames: [passing],
        cells: [title],
      }),
      "EMBEDDED_REJECTED superseded",
    );
    const refused = await this.#frame(a, 12, 8);
    await this.#act({
      op: "pass",
      writer: r.writer,
      counter: 10,
      frames: [refused],
      claimed: { writer: a.writer, counter: 8 },
      cells: [title],
    });
    this.#expect(
      "a record that read the cell takes no claim its writer's refused record passed on",
      await this.#act({
        op: "blind",
        writer: r.writer,
        counter: 11,
        cells: [title],
        read: [`${row.table}\u0000${row.rowId}\u0000`],
      }),
      "ok 0",
    );
    this.#expect(
      "the next that overwrites it blind does",
      await this.#act({ op: "blind", writer: r.writer, counter: 12, cells: [title] }),
      "ok 1",
    );
    this.#expect(
      "the refused claimant's claimed record, every write a standing claimed cell",
      await this.#act({
        op: "supersede",
        writer: a.writer,
        counter: 8,
        frames: [refused],
        cells: [title],
      }),
      "EMBEDDED_REJECTED superseded",
    );

    await this.#act({ op: "audience", writer: a.writer, counter: 0 });
    this.#expect(
      "an envelope whose handle names the row's current audience",
      await this.#act({ op: "moved", writer: a.writer, counter: 0, root: CURRENT.slice(0, 16) }),
      "ok 0",
    );
    this.#expect(
      "an envelope whose handle names the audience the row left, whatever its device states",
      await this.#act({ op: "moved", writer: a.writer, counter: 0, root: LEFT.slice(0, 16) }),
      "EMBEDDED_REJECTED moved",
    );
    this.#expect(
      "an envelope whose handle no filed sender record names, which its device appends first",
      await this.#act({ op: "moved", writer: a.writer, counter: 0, root: "33".repeat(8) }),
      "EMBEDDED_REJECTED moved",
    );
    this.#cost("moved");

    await this.#holds(a, r);
    await this.#mutation(a);
    await this.#synthesized(a);
    await this.#act({
      op: "claim",
      writer: r.writer,
      counter: 7,
      frames: [await this.#frame(z, 1, 1)],
      claimed: { writer: z.writer, counter: 1 },
      cells: [{ ...row, cell: "title" }],
    });
    const before = await this.#act({ op: "claims", writer: z.writer, counter: 0 });
    await this.#registry.mutation("replicas:retire", { replica: z.replica });
    this.#cost("retire");
    this.#expect(
      "a retired replica's claimed records hold no claim",
      `${before} -> ${await this.#act({ op: "claims", writer: z.writer, counter: 0 })}`,
      "ok 1 -> ok 0",
    );

    const answered = {
      prints: new Uint8Array(8).buffer,
      changes: [],
      files: [],
      resultHash: "",
      rooms: new Uint8Array(1).buffer,
    };
    this.#expect(
      "a run again whose rows and result held still but whose marks moved is carried",
      Page.carries(answered, new Uint8Array(8).buffer, 0),
      true,
    );
    const { rooms: _rooms, ...roomless } = answered;
    this.#expect(
      "one with no room rows and nothing new is not",
      Page.carries(roomless, new Uint8Array(8).buffer, 0),
      false,
    );
    this.#expect(
      "a keyless e.audience table's audience field",
      defineEmbeddedSchema({
        teams: replicatedTable({ name: v.string() }),
        seats: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
        tasks: replicatedTable({ team: e.audience(v.id("teams")), title: v.string() }),
      }).analysis.placements.audiences.tasks,
      "team",
    );
    const unioned = defineEmbeddedSchema({
      teams: replicatedTable({ name: v.string() }),
      seats: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
      files: replicatedTable(
        v.union(
          v.object({ team: e.audience(v.id("teams")), file: v.id("_storage") }),
          v.object({ team: e.audience(v.id("teams")), sealed: e.sealed(v.string(), "team") }),
        ),
      ),
    }).analysis;
    this.#expect(
      "a union table's members name its audience, and a member's sealed field seals under it",
      `${unioned.placements.audiences.files} ${unioned.storeSchema.tables
        .find(({ name }) => name === "files")
        ?.sealedFields?.map(({ field, audience, table }) => `${field}:${audience}:${table}`)
        .join(",")}`,
      "team sealed:team:teams",
    );
    const seated = {
      teams: replicatedTable({ name: v.string() }),
      seats: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
    };
    this.#expect(
      "a table naming two audience fields",
      this.#defined({
        ...seated,
        tasks: replicatedTable({
          team: e.audience(v.id("teams")),
          other: e.audience(v.id("teams")),
        }),
      }),
      "refused",
    );
    this.#expect(
      "a sealed field naming another audience field than its table's",
      this.#defined({
        ...seated,
        tasks: replicatedTable({
          team: e.audience(v.id("teams")),
          other: v.id("teams"),
          title: e.sealed(v.string(), "other"),
        }),
      }),
      "refused",
    );
    this.#expect(
      "an audience table naming an audience of its own",
      this.#defined({
        teams: replicatedTable({ parent: e.audience(v.id("teams")) }),
        seats: replicatedTable({ team: v.id("teams"), user: e.readers("team") }),
      }),
      "refused",
    );
    this.#expect(
      "a table naming one audience field, its sealed fields alike",
      this.#defined({
        ...seated,
        tasks: replicatedTable({
          team: e.audience(v.id("teams")),
          title: e.sealed(v.string(), "team"),
        }),
      }),
      "defined",
    );

    await this.#bound(a, r);
    this.#watched();
    this.#cloned();
    await this.#homes();
    this.lines.push(`roomed: ${this.#held ? "held" : "RED"}`);
    return this.#held;
  }

  /**
   * {@link Ranked}: a frame's header is bound to the record pushing it, its writer and counter the
   * record's, and verified under the key the room's logs give its author, never the directory's
   * current row: one naming another record or another member's author is refused, and a device
   * whose row a new key replaced or a removal deleted still has its framed records admitted.
   */
  async #bound(a: Device, r: Device): Promise<void> {
    this.#expect(
      "a frame naming another counter than its record's",
      await this.#act({
        op: "admit",
        writer: a.writer,
        counter: 30,
        frames: [await this.#frame(a, 20, 31)],
      }),
      "EMBEDDED_INVALID_ARGUMENT undefined",
    );
    this.#expect(
      "a frame naming another writer than its record's",
      await this.#act({
        op: "admit",
        writer: a.writer,
        counter: 32,
        frames: [await this.#frame(a, 21, 32, { writer: r.writer })],
      }),
      "EMBEDDED_INVALID_ARGUMENT undefined",
    );
    this.#expect(
      "a member's frame naming another member's room author",
      await this.#act({
        op: "admit",
        writer: r.writer,
        counter: 33,
        frames: [await this.#frame(r, 1000, 33, { author: a.author })],
      }),
      "EMBEDDED_INVALID_ARGUMENT undefined",
    );
    const queued = await this.#frame(a, 22, 34);
    const restored = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const relisted = Hex.encode(
      new Uint8Array(await crypto.subtle.exportKey("raw", restored.publicKey)),
    );
    await this.#registry.mutation("directory:write", {
      principal: a.principal,
      user: a.principal,
      key: relisted,
      replica: a.replica,
      published: Roomed.#public(relisted),
    });
    this.#expect(
      "a record framed before a restore listed a new key for its writer",
      await this.#act({ op: "admit", writer: a.writer, counter: 34, frames: [queued] }),
      "ok 1",
    );
    await this.#act({ op: "unlist", writer: a.writer, counter: 0 });
    this.#expect(
      "a record of a device a removal unlisted",
      await this.#act({
        op: "admit",
        writer: a.writer,
        counter: 35,
        frames: [await this.#frame(a, 23, 35)],
      }),
      "ok 1",
    );
    this.#cost("admit bound");
  }

  /** {@link Homes}: a member's read of its co-members' homes among the keys it names. */
  async #homes(): Promise<void> {
    const a = await this.#device("d4".repeat(16), { account: 4, device: 1 }, "dana");
    const b = await this.#device("e5".repeat(16), { account: 5, device: 1 }, "erin");
    const c = await this.#device("f6".repeat(16), { account: 6, device: 1 }, "fay");
    await this.#registry.mutation("directory:write", {
      principal: "erin",
      user: "erin",
      key: b.key,
      relay: RELAY,
      replica: b.replica,
      published: Roomed.#public(b.key),
    });
    await this.#act({
      op: "seated",
      writer: "",
      counter: 0,
      root: SEATED,
      seats: [
        { user: "dana", root: "d4".repeat(32), key: a.key, member: true },
        { user: "erin", root: "e5".repeat(32), key: b.key, member: true },
        { user: "fay", root: "f6".repeat(32), key: c.key, member: false },
      ],
    });
    const read = async (principal: string, keys: string[]): Promise<string> => {
      try {
        const answered: unknown = await this.#registry.mutation("roomed:homes", {
          principal,
          root: SEATED,
          keys,
        });
        if (!Array.isArray(answered)) return "no answer";
        return answered
          .map((home) => {
            const key: unknown = Reflect.get(Object(home), "key");
            const relay: unknown = Reflect.get(Object(home), "relay");
            const who = key === a.key ? "dana" : key === b.key ? "erin" : "other";
            return `${who}@${typeof relay === "string" ? relay : "none"}`;
          })
          .join(",");
      } catch (error) {
        if (!(error instanceof ConvexError)) throw error;
        return String(Reflect.get(Object(error.data), "code"));
      }
    };
    this.#expect(
      "a member reads the homes of the seated keys it names, and of no other",
      await read("dana", [b.key, c.key, a.key, "00".repeat(32)]),
      `erin@${RELAY},dana@none`,
    );
    this.#cost("homes, 4 keys named");
    await read("dana", [b.key]);
    this.#cost("homes, 1 key named");
    this.#expect(
      "a caller the audience does not name is refused",
      await read("fay", [a.key, b.key]),
      "EMBEDDED_INVALID_ARGUMENT",
    );
  }

  /** {@link SupersededLaw}: `structuredClone` of a room row as a mutation's handler holds it
   * returns the plain value Convex would, and counts the clone a read of all of it. */
  #cloned(): void {
    const watched = new Watched();
    const row = watched.row("notes", "n5", { _id: "n5", title: "t", tags: ["a"] });
    const clone = (value: unknown): string => {
      try {
        return JSON.stringify(structuredClone(value));
      } catch (error) {
        return error instanceof Error ? error.name : "thrown";
      }
    };
    const clones = new Clones();
    clones.open();
    const cloned = clone(row);
    clones.close();
    this.#expect(
      "a room row clones as its plain value, the clone a read of all of it",
      `${cloned} ${[...watched.fields]
        .map((field) => field.replaceAll("\u0000", "/"))
        .sort()
        .join(" ")}`,
      '{"_id":"n5","title":"t","tags":["a"]} notes/n5/',
    );
  }

  /** {@link SupersededLaw}: a room row's reads as a mutation's handler makes them: a field the row
   * lacks, an `in`, an `Object.hasOwn`, and a listing of its keys, each counted. */
  #watched(): void {
    const watched = new Watched();
    const handed = watched.row("notes", "n3", { _id: "n3", title: "t", shared: ["carol"] });
    const visible =
      handed.archived === undefined && !("hidden" in handed) && Object.hasOwn(handed, "title");
    const listed = watched.row("notes", "n4", { _id: "n4", title: "u" });
    const keys = Object.keys(listed).length;
    watched.seal();
    const after = handed.shared;
    this.#expect(
      "a room row's absent, `in`, `hasOwn` and listed reads, none once sealed",
      `${visible} ${keys} ${JSON.stringify(after)} ${[...watched.fields]
        .map((field) => field.replaceAll("\u0000", "/"))
        .sort()
        .join(" ")}`,
      'true 2 ["carol"] notes/n3/archived notes/n3/hidden notes/n3/title notes/n4/ notes/n4/title',
    );
  }
}

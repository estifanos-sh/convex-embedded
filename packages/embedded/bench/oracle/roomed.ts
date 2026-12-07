/**
 * `roomed`: the deployment's half of a room ({@link Ranked}, {@link SupersededLaw}, {@link Audience},
 * {@link Projected}) over the component's own `Room` and `rooms` module, each act in a transaction of
 * its own over the oracle's store, the frames signed by real Ed25519 device keys the directory
 * lists. A unit's marks move only in the transaction that renders it: a frame its push admitted and
 * deferred stays undecided at the unit until its fold takes it, and a cell's source is its
 * renderer's reference. A record every write of which is a standing claimed cell is refused
 * `EMBEDDED_REJECTED` `superseded`; a mixed one commits, and a claimant that read the row claims
 * nothing; one that read only another field of the row claims the cell; a claim goes at its record's
 * refusal and at its replica's retirement. A held field's fold takes its framed records' marks and
 * its last record's source, and every cell no frame made, a device's record or the deployment's own
 * mutation, takes a synthesized source of the reserved author one depth above what it replaced,
 * moving no mark. A frame its writer's directory key did not sign is refused. A late sealed write whose
 * envelope's sender handle names only another audience's filed sender records, or none, is refused
 * `moved`, from the envelope and the deployment's own records, never a device's word: a device
 * appends its sender record before any push that seals under it. A run again of a
 * room's rows carries their units whenever it runs, so a mark that moves where the rows do not
 * reaches the device; and a keyless `e.audience` table is a room table as a sealed one is. A lease lists exactly the rows
 * read and not returned, the streams with their index, filters and whether the handler touched
 * them, and each returned room row's fields its handler read, names the units its answer carries
 * in place of a snapshot time, so one answer signs one lease, and verifies under the deployment's
 * lease key. A member reads the home relays of the listed devices its audience seats among the keys
 * it names, and of no other key; a caller the audience does not name is refused ({@link Homes}).
 */
import { ConvexError, type JSONValue, v } from "convex/values";

import { Keyrings } from "../../src/component/keyring";
import { homeValidator } from "../../src/component/listed";
import { Room } from "../../src/component/room";
import { internalMutation } from "../../src/component/server";
import { Hex } from "../../src/lib/digest";
import { Reader } from "../../src/lib/reader";
import { Header } from "../../src/sequence/room/header";
import { Marks } from "../../src/sequence/room/marks";
import { Reference } from "../../src/sequence/room/reference";
import type { Author } from "../../src/sequence/room/rank";
import { IndexKey } from "../../src/server/key";
import { Answer } from "../../src/server/answer";
import { Lease } from "../../src/server/lease";
import { Stream } from "../../src/server/stream";
import { Page } from "../../src/server/page";
import { defineEmbeddedSchema } from "../../src/schema/define";
import { replicatedTable } from "../../src/schema/table";
import { e } from "../../src/schema/values";
import type { QueryRow } from "../../src/server/query";
import { Writer } from "../../src/sequence/id";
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
const act = internalMutation({
  args: {
    op: v.union(
      v.literal("render"),
      v.literal("admit"),
      v.literal("claim"),
      v.literal("supersede"),
      v.literal("moved"),
      v.literal("audience"),
      v.literal("synthesize"),
      v.literal("folded"),
      v.literal("release"),
      v.literal("claims"),
      v.literal("seated"),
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
    taken: v.optional(v.array(v.object({ writer: v.string(), counter: v.number() }))),
    seats: v.optional(
      v.array(
        v.object({ user: v.string(), root: v.string(), key: v.string(), member: v.boolean() }),
      ),
    ),
  },
  returns: v.number(),
  handler: async (ctx, args) => {
    const room = new Room(ctx);
    switch (args.op) {
      case "audience": {
        const left = await ctx.db.insert("keyrings", {
          root: "bb".repeat(32),
          table: "spaces",
          row: "s0",
          head: "",
          length: 0,
        });
        const current = await ctx.db.insert("keyrings", {
          root: ROOT,
          table: "spaces",
          row: ROOM,
          head: "",
          length: 0,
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
        });
        let at = 0;
        for (const { user, root, key, member } of args.seats ?? []) {
          const account = await ctx.db.insert("keyrings", { root, user, head: "", length: 0 });
          await ctx.db.insert("seats", { keyring: account, member: key, joined: true });
          if (!member) continue;
          await ctx.db.insert("entries", {
            keyring: audience,
            at,
            bytes: new ArrayBuffer(0),
            member: root,
          });
          at += 1;
        }
        return at;
      }
      case "moved":
        await room.moved([{ table: "spaces", row: ROOM, handle: args.root ?? "" }]);
        return 0;
      case "admit":
        return (await room.admit(args.writer, args.counter, args.frames)).length;
      case "render": {
        const [frame] = await room.admit(args.writer, args.counter, args.frames);
        if (frame === undefined || args.unit === undefined) return 0;
        await room.render(
          args.unit,
          [{ writer: args.writer, counter: args.counter, reference: frame.reference }],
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
      case "release":
        return await room.release(args.writer, args.hosted === true ? undefined : args.counter);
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
      case "supersede": {
        const frames = await room.admit(args.writer, args.counter, args.frames);
        await room.supersede(frames, args.cells, true);
        return 0;
      }
    }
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

  constructor() {
    this.#registry = new Registry(new Versions());
    this.#registry.add("roomed:act", act);
    this.#registry.add("roomed:homes", homes);
  }

  async #device(replica: string, author: Author, principal: string): Promise<Device> {
    const keys = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const raw = new Uint8Array(await crypto.subtle.exportKey("raw", keys.publicKey));
    await this.#registry.mutation("directory:write", {
      principal,
      key: Hex.encode(raw),
      replica,
    });
    return { replica, key: Hex.encode(raw), writer: Writer.replica(replica).hex, author, keys };
  }

  async #frame(device: Device, turn: number, counter = 0) {
    const header = new Header(
      device.author,
      turn,
      1,
      new Uint8Array(32),
      { successions: 0, removals: 0 },
      new Uint8Array(32).fill(turn),
      Hex.decode(device.writer) ?? new Uint8Array(17),
      BigInt(counter),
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
      const answered = await this.#registry.mutation("roomed:act", {
        frames: [],
        cells: [],
        read: [],
        ...args,
      });
      return `ok ${String(answered)}`;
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

  async #marks(table: string, rowId: string, unit: string): Promise<Marks | undefined> {
    const rows: unknown = await this.#registry.query("rooms:units", { rows: [{ table, rowId }] });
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

  async #source(table: string, rowId: string, unit: string, cell: string): Promise<number> {
    const rows: unknown = await this.#registry.query("rooms:units", { rows: [{ table, rowId }] });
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
    const rows: unknown = await this.#registry.query("rooms:units", { rows: [{ table, rowId }] });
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
      frames: [await this.#frame(a, 11)],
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
    this.#expect("a held fold decides its framed record", marks?.decides(a.author, 11), true);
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
      (await this.#marks(unit.table, unit.rowId, unit.unit))?.decides(a.author, 11),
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
      (await this.#marks("notes", "n2", ""))?.decides(a.author, 0) ?? false,
      false,
    );
  }

  #expect(step: string, seen: unknown, wanted: unknown): void {
    const held = seen === wanted;
    this.#held &&= held;
    this.lines.push(`roomed ${step}: ${String(seen)}${held ? "" : `, wanted ${String(wanted)}`}`);
  }

  async check(): Promise<boolean> {
    const a = await this.#device("a1".repeat(16), { account: 1, device: 1 }, "alice");
    const r = await this.#device("b2".repeat(16), { account: 2, device: 1 }, "bob");
    const row = { table: "notes", rowId: "n1" };

    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 1,
      frames: [await this.#frame(a, 5)],
      unit: { ...row, unit: "" },
      cells: [{ ...row, cell: "title" }],
    });
    this.#cost("render");
    const plain = await this.#marks(row.table, row.rowId, "");
    this.#expect("a rendered frame decided at its unit", plain?.decides(a.author, 5), true);
    this.#expect("the next turn undecided", plain?.decides(a.author, 6), false);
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
        frames: [await this.#frame(a, 6)],
      }),
      "ok 1",
    );
    this.#cost("admit");
    const unfolded = await this.#marks(row.table, row.rowId, "count");
    this.#expect(
      "the deferred +1 undecided before its fold",
      unfolded?.decides(a.author, 6) ?? false,
      false,
    );
    await this.#act({
      op: "render",
      writer: a.writer,
      counter: 2,
      frames: [await this.#frame(a, 6)],
      unit: { ...row, unit: "count" },
      cells: [{ ...row, cell: "count" }],
    });
    const folded = await this.#marks(row.table, row.rowId, "count");
    this.#expect("the deferred +1 decided by its fold's mark", folded?.decides(a.author, 6), true);
    this.#expect(
      "the plain unit's mark unmoved by the fold",
      (await this.#marks(row.table, row.rowId, ""))?.decides(a.author, 6),
      false,
    );

    const forged = await this.#frame(a, 7);
    const wrong = await this.#frame(r, 7);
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
        writer: r.writer,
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
    await this.#synthesized(a);
    const z = await this.#device("c3".repeat(16), { account: 3, device: 1 }, "carol");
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

    await this.#lease();
    await this.#homes();
    this.lines.push(`roomed: ${this.#held ? "held" : "RED"}`);
    return this.#held;
  }

  /** {@link Homes}: a member's read of its co-members' homes among the keys it names. */
  async #homes(): Promise<void> {
    const a = await this.#device("d4".repeat(16), { account: 4, device: 1 }, "dana");
    const b = await this.#device("e5".repeat(16), { account: 5, device: 1 }, "erin");
    const c = await this.#device("f6".repeat(16), { account: 6, device: 1 }, "fay");
    await this.#registry.mutation("directory:write", {
      principal: "erin",
      key: b.key,
      relay: RELAY,
      replica: b.replica,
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

  /** {@link Projected}: a lease's read set against what its run read. */
  async #lease(): Promise<void> {
    const rows: QueryRow[] = [
      {
        table: "notes",
        rowId: "n1",
        fields: { _id: "n1", title: "t", body: "b", tag: "x" },
        mergeFields: [],
      },
      {
        table: "notes",
        rowId: "n2",
        fields: { _id: "n2", title: "u", body: "c" },
        mergeFields: [],
      },
      {
        table: "users",
        rowId: "u1",
        fields: { _id: "u1", name: "n", body: "b" },
        mergeFields: [],
      },
      {
        table: "users",
        rowId: "u2",
        fields: { _id: "u2", name: "m" },
        mergeFields: ["body"],
        lazy: ["body"],
      },
    ];
    const disclosed = Answer.disclosed(
      [rows[0]?.fields, { ...rows[2]?.fields, role: "owner" }, rows[3]?.fields],
      rows,
    );
    const read = {
      table: "notes",
      lo: new ArrayBuffer(0),
      hi: Uint8Array.of(0xff).buffer,
      page: { order: "asc" as const, edge: null, rows: 1 },
    };
    const filter: JSONValue = { $eq: [{ $field: "tag" }, { $literal: "x" }] };
    const prefix = IndexKey.encode(["s1"]);
    const untouched = new Stream(read, "by_title", [filter], prefix);
    const touched = new Stream(
      { ...read, lo: Uint8Array.of(1).buffer },
      "by_creation_time",
      [],
      new Uint8Array(0),
    );
    const page = touched.watch([{ _id: "n1" }]);
    this.#expect("a stream whose page its handler read is touched", page[0]?._id, "n1");
    untouched.watch([{ _id: "n1" }]);
    untouched.seal();
    touched.seal();
    const caps = new Uint8Array(32).fill(7);
    const units = Lease.units(Uint8Array.of(1, 2, 3));
    const fields = new Set(["notes\u0000n1\u0000title", "notes\u0000n2\u0000title"]);
    const roomed = {
      roomed: (table: string) => table === "notes",
      room: (table: string, rowId: string, row: Record<string, unknown> | undefined) =>
        table === "notes" ? (row?.space ?? (rowId === "n3" ? "s2" : "s1")) : undefined,
      audiences: { notes: "space" },
    };
    const pinned = new Stream(
      { ...read, lo: Uint8Array.of(2).buffer },
      "by_space",
      [],
      IndexKey.encode(["s2"]),
      false,
      new Map([["space", "s2"]]),
    );
    pinned.seal();
    const other: QueryRow = {
      table: "notes",
      rowId: "n3",
      fields: { _id: "n3", title: "v" },
      mergeFields: [],
    };
    const parts = Lease.split(roomed, [untouched, touched, pinned], [...rows, other]);
    const part = (room: string) => {
      const held = parts.get(room);
      return `${held?.rows.map(({ rowId }) => rowId).join(",")}/${held?.streams.map((each) => (each instanceof Stream ? each.index : "")).join(",")}`;
    };
    this.#expect(
      "an answer's leases, one a room: each its room's rows, its room's pinned streams and the unpinned ones, no table no room holds",
      `${[...parts.keys()].join(",")} ${part("s1")} ${part("s2")}`,
      "s1,s2 n1,n2/by_title,by_creation_time n3/by_space,by_title,by_creation_time",
    );
    const s1 = parts.get("s1");
    const signed = async (key: Uint8Array, units: Uint8Array) =>
      new Uint8Array(
        await new Lease(
          "s1",
          "user|alice",
          "notes:list",
          { space: "s1" },
          units,
          s1?.streams ?? [],
          s1?.rows ?? [],
          disclosed,
          fields,
        ).sign(key),
      );
    const lease = await signed(caps, units);
    const again = await signed(caps, units);
    const moved = await signed(caps, Lease.units(Uint8Array.of(1, 2, 4)));
    const body = lease.subarray(0, lease.length - 64);
    const input = new Reader(body);
    input.byte();
    const key = input.take(32).slice();
    const room = input.str();
    const principal = input.str();
    const named = Hex.encode(input.take(32));
    const query = input.str();
    input.take(32);
    const reads = Array.from({ length: input.count() }, () => {
      const table = input.str();
      const id = input.str();
      return `${table}/${id}`;
    });
    const streams = Array.from({ length: input.count() }, () => {
      const table = input.str();
      const index = input.str();
      const lo = Hex.encode(input.bytes());
      const hi = Hex.encode(input.bytes());
      input.byte();
      const clean = input.byte();
      const filters = Array.from({ length: input.count() }, () => input.str());
      return `${table}/${index}/${lo}-${hi}/${clean}/${filters.join("|")}`;
    });
    const returned = Array.from({ length: input.count() }, () => {
      const table = input.str();
      const id = input.str();
      const fields = Array.from({ length: input.count() }, () => input.str());
      return `${table}/${id}:${fields.join(",")}`;
    });
    const verifier = await crypto.subtle.importKey("raw", key, ED25519, false, ["verify"]);
    this.#expect("the lease names its query", query, "notes:list");
    this.#expect(
      "the lease names its room and its caller",
      `${room} ${principal}`,
      "s1 user|alice",
    );
    this.#expect(
      "the lease's reads: the rows read, not returned, a row its answer withholds for an unread collaborative field among them",
      reads.join(" "),
      "notes/n2",
    );
    this.#expect(
      "the lease's streams: index, whole-key bounds after the equality prefix, untouched, filters",
      streams.join(" "),
      `notes/by_title/${Hex.encode(prefix)}-${Hex.encode(prefix)}ff/1/${JSON.stringify(filter)} notes/by_creation_time/01-ff/0/`,
    );
    this.#expect(
      "the lease's returned rows: a room row's fields read, nothing of another table",
      returned.join(" "),
      "notes/n1:title",
    );
    this.#expect("the lease names its answer's units", named, Hex.encode(units));
    this.#expect(
      "one answer's units sign one lease, other units another",
      `${Hex.encode(lease) === Hex.encode(again)} ${Hex.encode(lease) === Hex.encode(moved)}`,
      "true false",
    );
    this.#expect(
      "the lease verifies under its key",
      await crypto.subtle.verify(ED25519, verifier, lease.subarray(lease.length - 64), body),
      true,
    );
    this.costs.push(
      `roomed lease: ${lease.length} B for 1 read, 2 streams (1 filter), 1 returned row of 4 fields`,
    );
  }
}

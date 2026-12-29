// The bytes each writer of the deployment's stored layouts writes for fixed values, a line each,
// which the `wire` identity digests (docs/spec/sync/contracts.yaml, Stored). The component's schema
// declares such a column as `bytes`, or as text, so its declaration shows nothing of the layout
// inside, and a body that writes it in another order keeps every signature. Each value below
// differs from its neighbours, so two of them written in each other's place are other bytes, and
// every arm of a union is written. `surfaces.ts` loads this through the package's own resolver.
import type { GenericValidator, Value } from "convex/values";

import { Addressed } from "../../packages/embedded/src/component/chunked/addressed.ts";
import { Folds } from "../../packages/embedded/src/component/chunked/folds.ts";
import { Records } from "../../packages/embedded/src/component/chunked/records.ts";
import { State } from "../../packages/embedded/src/component/chunked/state.ts";
import {
  DOC,
  type Doc,
  type Effect,
  Engine,
  type Handed,
  type Lent,
  type Row,
} from "../../packages/embedded/src/component/engine.ts";
import { Revisions } from "../../packages/embedded/src/component/revision.ts";
import { Room } from "../../packages/embedded/src/component/room.ts";
import schema from "../../packages/embedded/src/component/schema.ts";
import { Judged } from "../../packages/embedded/src/component/sequenced/judged.ts";
import { Receipts } from "../../packages/embedded/src/component/sequenced/receipts.ts";
import { Taken } from "../../packages/embedded/src/component/sequenced/taken.ts";
import { UnitRow } from "../../packages/embedded/src/component/unitrow.ts";
import { Hex } from "../../packages/embedded/src/lib/digest.ts";
import {
  type Body,
  type Op as KeyringOp,
  writeEntry,
  writePublic,
  writeSender,
  writeWrap,
} from "../../packages/embedded/src/lib/sealed.ts";
import { TableNumber } from "../../packages/embedded/src/lib/table.ts";
import { Writer as Bytes } from "../../packages/embedded/src/lib/writer.ts";
import { Embedded, embeddedValidator } from "../../packages/embedded/src/schema/embedded.ts";
import { Pairs } from "../../packages/embedded/src/schema/pairs.ts";
import { Tie } from "../../packages/embedded/src/sequence/chunk/tie.ts";
import { Reference } from "../../packages/embedded/src/sequence/room/reference.ts";
import type { Kind } from "../../packages/embedded/src/sequence/schema.ts";
import { Writer } from "../../packages/embedded/src/sequence/writer.ts";

type Sample = Uint8Array | ArrayBuffer | string;

/** `length` bytes counting up from `from`. */
const run = (from: number, length: number): Uint8Array =>
  Uint8Array.from({ length }, (_, at) => (from + at) % 256);

const written = (write: (out: Bytes) => void): Uint8Array => Bytes.encode(write);

const ALICE = Writer.replica("alice");
const BOB = Writer.replica("bob");
const VALUE: Value = { a: [1n, 2.5, null, true, "é"], b: run(1, 2).slice().buffer };

/** The chunk core's layouts (docs/spec/fields/log.yaml, Parted): what the engine writes of a field
 * holding every container, filled and then edited, under a bound small enough to split chunks. */
class Chunks {
  static readonly #TIE = new Tie(0x01020304, 0x05060708);
  static readonly #BOUND = { bytes: 64, chars: 8, runs: 4 };
  static readonly #KIND: Kind = {
    kind: "map",
    fields: [
      ["count", { kind: "count" }],
      ["list", { kind: "list", item: { kind: "map", fields: [["t", { kind: "text" }]] } }],
      ["rich", { kind: "rich" }],
      ["set", { kind: "set" }],
      ["text", { kind: "text" }],
      ["tree", { kind: "tree", item: { kind: "map", fields: [["v", { kind: "count" }]] } }],
    ],
  };
  static readonly #WRITTEN: readonly Value[] = [
    {
      count: 3,
      list: [{ t: "a" }, { t: "b" }],
      rich: { text: "héy there", marks: [{ from: 0, to: 3, key: "bold", value: true }] },
      set: ["x", "y"],
      text: "abcdefgh".repeat(4),
      tree: [{ v: 1 }, { v: 2, parent: 0 }],
    },
    {
      count: 7,
      list: [{ t: "c" }],
      rich: { text: "hey", marks: [] },
      set: ["y", "z"],
      text: "abcXdefgh".repeat(2),
      tree: [],
    },
  ];

  readonly #docs: Doc[] = [];
  readonly #rows: Row[] = [];

  constructor() {
    const kind = Chunks.#KIND;
    const empty = {
      count: 0,
      list: [],
      rich: { text: "", marks: [] },
      set: [],
      text: "",
      tree: [],
    };
    const laid = Engine.laid({ kind, value: empty, floor: 0, bound: Chunks.#BOUND });
    const held = new Map(laid.held.map((doc) => [Chunks.#key(doc), doc]));
    this.#docs.push(...laid.held);
    let next = laid.next;
    let work: Uint8Array | undefined;
    for (const [at, value] of Chunks.#WRITTEN.entries()) {
      const shaped = { kind, named: undefined, floor: 0 };
      const corrected = Chunks.#moved(held, (handed) =>
        Engine.correct({
          ...shaped,
          author: { deployment: true, own: 1 },
          tie: Chunks.#TIE,
          counter: 100 * at,
          born: false,
          written: value,
          shown: undefined,
          handed,
        }),
      );
      const record = { edits: corrected.rows, own: 1, tie: Chunks.#TIE, judge: "none" } as const;
      const written = Chunks.#moved(held, (handed) =>
        Engine.write({
          ...shaped,
          bytes: 0,
          bound: Chunks.#BOUND,
          finish: { version: at + 1, next },
          opened: undefined,
          work,
          records: [record],
          ties: new Map(),
          handed,
        }),
      );
      this.#rows.push(...corrected.rows);
      this.#docs.push(...written.held);
      for (const doc of written.held) held.set(Chunks.#key(doc), doc);
      next = written.next;
      work = written.work;
    }
  }

  static #key({ ref }: Doc): string {
    return `${ref.address.join("/")} ${ref.tag} ${ref.number ?? ""}`;
  }

  /** The documents `call` lacks are ones the field never stored. */
  static #moved<T>(held: ReadonlyMap<string, Doc>, call: (handed: Handed) => Effect<T>): T {
    const absent: Lent[] = [];
    for (;;) {
      const effect = call({ mapsAbsent: true, docs: [...held.values(), ...absent] });
      if (effect.kind === "moved") return effect.value;
      if (effect.kind !== "lacked") throw new Error(`the chunk samples' call: ${effect.kind}`);
      for (const ref of effect.docs)
        absent.push({ ref, bytes: ref.tag === DOC.under ? new Uint8Array(1) : null });
    }
  }

  documents(...tags: number[]): Uint8Array[] {
    const found = this.#docs.filter(({ ref }) => tags.includes(ref.tag));
    if (found.length === 0)
      throw new Error(`the chunk samples hold no document of ${tags.join(", ")}`);
    return found.map(({ bytes }) => bytes);
  }

  state(): Uint8Array {
    const root = new Map(
      this.#docs.map((doc) => [`${doc.ref.address.join("/")} ${doc.ref.tag}`, doc]),
    );
    const bytes = (address: readonly string[], tag: number): Uint8Array | undefined =>
      root.get(`${address.join("/")} ${tag}`)?.bytes;
    const routed = (address: readonly string[]) => {
      const router = bytes(address, DOC.router) ?? new Uint8Array();
      const directory = bytes(address, DOC.shelves);
      return { address, router, ...(directory === undefined ? {} : { directory }) };
    };
    const nested = ["list", "rich", "set", "text", "tree"].map((name) => routed([name]));
    const { router, directory } = routed([]);
    const [head] = this.documents(DOC.chunk);
    return new State(router, directory, head, nested).encode();
  }

  folds(): Sample {
    const head = { version: { counter: 1, nonce: "0102" }, digest: "0304", folds: undefined };
    const landed = { writer: ALICE.hex, index: 55, counter: 56, ops: this.#rows };
    const kept = Folds.decode(head).keep(
      { digest: "050607", landed: [landed, landed] },
      { weight: 1 << 20, room: 1 << 20 },
    );
    if (kept === undefined) throw new Error("the kept fold's sample is past its room");
    return kept;
  }

  records(): Uint8Array {
    const ops = this.#rows;
    return new Records([
      { counter: 60, record: 61, ops },
      { counter: 62, record: 63, ops, correction: ops.slice(1) },
      { counter: 64, record: 65, ops, retracted: true },
    ]).encode();
  }

  correction(): Uint8Array {
    return Addressed.encode(this.#rows);
  }
}

/** A room's layouts (docs/spec/sync/peers.yaml, Housed). */
class Rooms {
  static readonly ROOM = "00".repeat(31) + "01";

  static readonly REFERENCE = new Reference(
    { account: 1, device: 2 },
    3,
    run(4, 32),
    { successions: 5, removals: 6 },
    7n,
  );

  static framed(room: string): ArrayBuffer {
    const bytes = written((out) => Rooms.REFERENCE.encode(out)).slice().buffer;
    return Room.framed({ room, bytes });
  }

  static units(): ArrayBuffer {
    const { unit } = new UnitRow({ unit: "u" }).unit(
      null,
      undefined,
      [
        { writer: ALICE.hex, counter: 8, frame: Room.frame(Rooms.framed("team")) },
        { writer: BOB.hex, counter: 9, frame: Room.frame(Rooms.framed(Rooms.ROOM)) },
      ],
      ["c", "d"],
    );
    return Embedded.encode([unit]);
  }
}

/** The sealed layouts (docs/spec/sync/keys.yaml, Keyring). */
class Seals {
  static readonly #PUBLIC = { suite: 2, key: run(1, 5) };
  static readonly #WRAP = { suite: 2, enc: run(6, 3), sealed: run(9, 4) };

  static public(): Uint8Array {
    return written((out) => writePublic(out, Seals.#PUBLIC));
  }

  static wrap(): Uint8Array {
    return written((out) => writeWrap(out, Seals.#WRAP));
  }

  static sender(): Uint8Array {
    const sender = {
      wrap: Seals.#WRAP,
      signer: run(13, 32),
      writer: run(45, 16),
      signature: run(61, 64),
    };
    return written((out) => writeSender(out, sender));
  }

  static entries(): Uint8Array {
    const [a, b, c] = [run(1, 32), run(33, 32), run(65, 32)];
    const nonce = run(97, 12);
    const recipient = Seals.#PUBLIC;
    const kinds = ["device", "link", "recovery", "account", "sealer"] as const;
    const member = { kind: "device", key: a } as const;
    const anchor = { account: c, length: 7, tip: b };
    const seen = { length: 9, tip: a };
    const ops: { [K in KeyringOp["op"]]: Extract<KeyringOp, { op: K }> } = {
      root: {
        op: "root",
        name: { kind: "row", table: "t", row: "r", keyed: true },
        member,
        public: recipient,
      },
      add: { op: "add", member, seen, via: [c, a], public: recipient },
      remove: { op: "remove", member },
      key: {
        op: "key",
        id: run(1, 16),
        recipient,
        prev: { nonce, sealed: run(5, 48) },
      },
      pin: { op: "pin", root: a },
      reset: { op: "reset", keep: b, public: recipient },
      linked: { op: "linked", key: a, nonce, sealed: b, public: recipient },
      labeled: { op: "labeled", nonce, sealed: run(3, 5) },
      succeeds: { op: "succeeds", root: a, length: 1, tip: b, successions: 2, generations: 3 },
      approved: { op: "approved", member: a, proof: b, public: recipient },
      invite: { op: "invite", key: a, recipient },
      invited: { op: "invited", invite: c, proof: run(2, 64) },
      anchor: { op: "anchor", seen: [anchor] },
      joined: { op: "joined", nonce, sealed: run(4, 112) },
    };
    const every: KeyringOp[] = [
      ...Object.values(ops),
      { op: "root", name: { kind: "account", user: "u" }, member },
      ...kinds.map((kind): KeyringOp => ({ op: "remove", member: { kind, key: c } })),
    ];
    const from = { length: 8, tip: c };
    const body: Omit<Body, "op"> = { suite: 2, prev: b, signer: a, anchor, from };
    return written((out) => {
      for (const op of every) writeEntry(out, { body: { ...body, op }, signature: run(6, 64) });
    });
  }
}

/**
 * Every column of bytes the component or an application's row holds, by its path, and each written
 * apart where the column holds one of several layouts. A column a hash, a key or a random draw fills
 * holds no layout: `whole` names it so, that one added is never passed by unread.
 */
const samples = (): Record<string, "whole" | readonly Sample[]> => {
  const chunks = new Chunks();
  return {
    "ancestry.writer": [ALICE.bytes],
    "ancestry.prior": [ALICE.bytes],
    "ancestry.succeeds": [BOB.bytes],
    "admissions.signer.key": "whole",
    "admissions.slot.seed": "whole",
    "admissions.slot.held.corrections.correction": [chunks.correction()],
    "admissions.slot.held.keyed.row": [chunks.records()],
    "admissions.slot.keyed.row": [chunks.records()],
    "receipts.entries.seed": "whole",
    "receipts.entries.held.corrections.correction": [chunks.correction()],
    "receipts.entries.held.keyed.row": [chunks.records()],
    "receipts.entries.keyed.row": [chunks.records()],
    "revisions.value": [Revisions.encoded(VALUE)],
    "chunkHeads.state": [chunks.state()],
    "chunkHeads.folds": [chunks.folds()],
    "chunkBodies.chunk": chunks.documents(DOC.chunk, DOC.ids, DOC.slots, DOC.values),
    "chunkMaps.map": chunks.documents(DOC.map),
    "published.public": [Seals.public()],
    "entries.bytes": [Seals.entries()],
    "wraps.recipient": "whole",
    "wraps.bytes": [Seals.wrap()],
    "invites.escrow.bytes": [Seals.wrap()],
    "senders.bytes": [Seals.sender()],
    "embedded.units": [Rooms.units()],
    "embedded.room": "whole",
    "embedded.pairs": [Stored.pairs()],
  };
};

/**
 * Every other column of text, by its table: an id, a name, a hash, a random draw, a hosted code, or
 * what the application wrote. One added is named here or sampled in
 * {@link Stored.texts}, that none is passed by unread.
 */
const PLAIN: Record<string, readonly string[]> = {
  ancestry: ["root", "hex", "identity"],
  admissions: [
    "writer",
    "identity",
    "session",
    "root",
    "prefix",
    "slot.effects.schedules.id",
    "slot.effects.uploads.url",
    "slot.effects.revisions.revId",
    "slot.effects.gone.table",
    "slot.effects.gone.rowId",
    "slot.error.reason",
    "slot.fields.field",
    "slot.held.code",
    "slot.held.keyed.field",
    "slot.held.keyed.address",
    "slot.bare.field",
    "slot.bare.digest",
    "slot.keyed.field",
    "slot.keyed.address",
    "signer.room",
    "signer.log",
  ],
  receipts: [
    "writer",
    "entries.effects.schedules.id",
    "entries.effects.uploads.url",
    "entries.effects.revisions.revId",
    "entries.effects.gone.table",
    "entries.effects.gone.rowId",
    "entries.error.reason",
    "entries.fields.field",
    "entries.held.code",
    "entries.held.keyed.field",
    "entries.held.keyed.address",
    "entries.bare.field",
    "entries.bare.digest",
    "entries.keyed.field",
    "entries.keyed.address",
    "forwarded",
  ],
  contracts: ["wire", "status.epoch", "handles.remint"],
  slices: ["status.table", "status.id"],
  uploads: [
    "identity",
    "replicaId",
    "localStorageId",
    "sha256",
    "sealed",
    "status.storageId",
    "status.claim.table",
    "status.claim.row",
    "status.claim.user",
  ],
  insertions: ["table", "rowId", "owner", "lineage"],
  mints: ["table", "prefix", "ids"],
  passes: [
    "work.rows.table",
    "work.rows.rowId",
    "work.rows.fields",
    "work.field",
    "work.generation",
    "work.items",
  ],
  revisions: [
    "revId",
    "mutationId",
    "parentRevId",
    "table",
    "rowId",
    "scope",
    "clears",
    "place",
    "call.path",
    "path",
    "refused",
  ],
  chunkHeads: [
    "field",
    "table",
    "rowId",
    "name",
    "version.nonce",
    "row.nonce",
    "digest",
    "seed",
    "seeded.nonce",
    "last.writer",
  ],
  chunkBodies: ["field", "generation", "address"],
  chunkMaps: ["field", "generation", "address"],
  chunkNames: ["field", "rowId", "writer"],
  directory: ["key", "principal", "relay", "writer"],
  directoryGone: ["key", "principal"],
  published: ["key", "principal", "name"],
  claims: ["digest", "table", "rowId", "cell", "writer", "claimed"],
  retired: ["writer", "key"],
  keyrings: ["root", "user", "table", "row", "head", "status.key", "status.successor", "succeeds"],
  accounts: ["user", "root"],
  entries: ["member", "key", "name", "account"],
  standings: ["member"],
  nodes: ["account", "device"],
  falls: ["account"],
  tenures: ["account", "device"],
  stagings: ["key", "device", "account"],
  seats: ["member"],
  wraps: ["key", "member"],
  invites: ["invite", "key", "token", "escrow.key", "account", "user"],
  senders: ["key", "sender"],
  filings: ["user", "handle", "table", "row"],
  embedded: ["versions.nonce", "lineage"],
};

export class Stored {
  static pairs(): ArrayBuffer {
    const table = "issues";
    const [id, own] = [run(1, 16), run(17, 16)].map((each) => TableNumber.encode(10_001, each));
    return Pairs.encode([
      { table, id, lineage: `${table}|0123456789abcdef0123456789abcdef1c75` },
      { table, id: own, lineage: own },
    ]).bytes;
  }

  /**
   * The text columns a writer packs, which a schema shows no layout of either. Every other column of
   * text is in {@link PLAIN}.
   */
  static texts(): Record<string, readonly Sample[]> {
    const inserts = [
      { ordinal: 1, id: "a" },
      { ordinal: 2, id: "b" },
    ];
    const verdicts = (["applied", "reminted", "replaced", "refused"] as const).map((verdict) => ({
      verdict,
    }));
    const taken = [Taken.encode(inserts)];
    const each = [Judged.encode(verdicts).each];
    return {
      "receipts.text": Object.values(Receipts.written({ value: VALUE })),
      "receipts.refusal": Object.values(
        Receipts.written({ refused: { message: "m", code: "C", data: VALUE } }),
      ),
      "receipts.entries.effects.inserts": taken,
      "receipts.entries.held.each": each,
      "admissions.slot.effects.inserts": taken,
      "admissions.slot.held.each": each,
    };
  }

  /** The path of every column of `kind` under `validator`. */
  static #columns(kind: "bytes" | "string", validator: GenericValidator, path: string): string[] {
    const under = (each: GenericValidator, at = path) => Stored.#columns(kind, each, at);
    switch (validator.kind) {
      case kind:
        return [path];
      case "object":
        return Object.entries(validator.fields).flatMap(([name, field]) =>
          under(field, path === "" ? name : `${path}.${name}`),
        );
      case "array":
        return under(validator.element);
      case "record":
        return under(validator.value);
      case "union":
        return validator.members.flatMap((member) => under(member));
      default:
        return [];
    }
  }

  /** Every column of `kind` the component or an application's row holds. */
  static columns(kind: "bytes" | "string"): Set<string> {
    return new Set([
      ...Object.entries(schema.tables).flatMap(([name, table]) =>
        Stored.#columns(kind, table.validator, name),
      ),
      ...Stored.#columns(kind, embeddedValidator(), "embedded"),
    ]);
  }

  /** The columns of `kind` that `named` leaves out, and those it names that no schema holds. */
  static #apart(kind: "bytes" | "string", named: ReadonlySet<string>): string[] {
    const declared = Stored.columns(kind);
    return [
      ...[...declared]
        .filter((column) => !named.has(column))
        .map((column) => `no sample of ${column}`),
      ...[...named]
        .filter((column) => !declared.has(column))
        .map((column) => `${column}, which no schema holds`),
    ];
  }

  /**
   * Every sample, `column hex` a line; fails unless the samples and {@link PLAIN} name exactly the
   * columns of bytes and of text.
   */
  static lines(rows: string): string {
    const bytes = samples();
    const folded = new Map<string, Uint8Array[]>();
    for (const line of rows.trim().split("\n")) {
      const [column = "", hex = ""] = line.split(" ");
      const row = Hex.decode(hex);
      if (row === undefined) throw new Error(`the module's sample of ${column} is no hex`);
      folded.set(column, [...(folded.get(column) ?? []), row]);
    }
    for (const [column, each] of folded) bytes[column] = each;
    const texts = Stored.texts();
    const plain = Object.entries(PLAIN).flatMap(([table, columns]) =>
      columns.map((column) => `${table}.${column}`),
    );
    const apart = [
      ...Stored.#apart("bytes", new Set(Object.keys(bytes))),
      ...Stored.#apart("string", new Set([...Object.keys(texts), ...plain])),
    ];
    if (apart.length > 0)
      throw new Error(`the stored layouts (tools/contract/stored.ts): ${apart.join(", ")}`);
    return Object.entries({ ...bytes, ...texts })
      .flatMap(([column, each]) =>
        each === "whole"
          ? []
          : each.map((sample) => {
              const written =
                typeof sample === "string" ? Bytes.utf8(sample) : new Uint8Array(sample);
              if (written.length === 0) throw new Error(`the sample of ${column} is empty`);
              return `${column} ${Hex.encode(written)}\n`;
            }),
      )
      .join("");
  }
}

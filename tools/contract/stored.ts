// The bytes each writer of the deployment's stored layouts writes for fixed values, a line each,
// which the `wire` identity digests (docs/spec/sync/contracts.yaml, Stored). The component's schema
// declares such a column as `bytes`, or as text, so its declaration shows nothing of the layout
// inside, and a body that writes it in another order keeps every signature. Each value below
// differs from its neighbours, so two of them written in each other's place are other bytes, and
// every arm of a union is written. `surfaces.ts` loads this through the package's own resolver.
import type { GenericValidator, Value } from "convex/values";

import { Addressed } from "../../packages/embedded/src/component/chunked/addressed.ts";
import { Container } from "../../packages/embedded/src/component/chunked/container.ts";
import { Folds } from "../../packages/embedded/src/component/chunked/folds.ts";
import { Records, writerTie } from "../../packages/embedded/src/component/chunked/records.ts";
import { State } from "../../packages/embedded/src/component/chunked/state.ts";
import { Revisions } from "../../packages/embedded/src/component/revision.ts";
import { Room } from "../../packages/embedded/src/component/room.ts";
import schema from "../../packages/embedded/src/component/schema.ts";
import { Fold } from "../../packages/embedded/src/component/sequenced/fold.ts";
import { Fragment } from "../../packages/embedded/src/component/sequenced/fragment.ts";
import { Judged } from "../../packages/embedded/src/component/sequenced/judged.ts";
import {
  between,
  FIRST_KEY,
  MIN_KEY,
} from "../../packages/embedded/src/component/sequenced/keys.ts";
import { Receipts } from "../../packages/embedded/src/component/sequenced/receipts.ts";
import { pathSlot } from "../../packages/embedded/src/component/sequenced/route.ts";
import { Taken } from "../../packages/embedded/src/component/sequenced/taken.ts";
import { View } from "../../packages/embedded/src/component/sequenced/view.ts";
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
import { Author } from "../../packages/embedded/src/sequence/chunk/author.ts";
import { Chunk } from "../../packages/embedded/src/sequence/chunk/codec.ts";
import { Dropped } from "../../packages/embedded/src/sequence/chunk/dropped.ts";
import type { Edit } from "../../packages/embedded/src/sequence/chunk/edits.ts";
import { Ids } from "../../packages/embedded/src/sequence/chunk/ids.ts";
import { Index } from "../../packages/embedded/src/sequence/chunk/index.ts";
import { ItemId } from "../../packages/embedded/src/sequence/chunk/items.ts";
import { OWN, type Run } from "../../packages/embedded/src/sequence/chunk/key.ts";
import { KeyMap } from "../../packages/embedded/src/sequence/chunk/map.ts";
import { Marks } from "../../packages/embedded/src/sequence/chunk/marks.ts";
import { Node } from "../../packages/embedded/src/sequence/chunk/node.ts";
import type { Op } from "../../packages/embedded/src/sequence/chunk/op.ts";
import { Rank } from "../../packages/embedded/src/sequence/chunk/rank.ts";
import { Router } from "../../packages/embedded/src/sequence/chunk/router.ts";
import { Seg } from "../../packages/embedded/src/sequence/chunk/seg.ts";
import { Directory } from "../../packages/embedded/src/sequence/chunk/shelves.ts";
import { Slots } from "../../packages/embedded/src/sequence/chunk/slots.ts";
import { type Span, Text } from "../../packages/embedded/src/sequence/chunk/text.ts";
import { Tie } from "../../packages/embedded/src/sequence/chunk/tie.ts";
import { Valued } from "../../packages/embedded/src/sequence/chunk/valued.ts";
import { Values } from "../../packages/embedded/src/sequence/chunk/values.ts";
import { Frontier } from "../../packages/embedded/src/sequence/fold/frontier.ts";
import { type Form, type Op as LogOp, Row } from "../../packages/embedded/src/sequence/fold/row.ts";
import { Id } from "../../packages/embedded/src/sequence/id.ts";
import { Rank as Order } from "../../packages/embedded/src/sequence/room/rank.ts";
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

/** The chunk core's layouts (docs/spec/fields/log.yaml, Parted). */
class Chunks {
  static readonly TIE = new Tie(0x01020304, 0x05060708);
  static readonly RUN: Run = [
    { kind: "inc", inc: 3 },
    { kind: "off", off: 4 },
    { kind: "at", position: 5, author: Author.device(6), tie: Chunks.TIE },
    { kind: "off", off: -7 },
    { kind: "escape", inc: 8 },
  ];
  static readonly ID = new ItemId(Author.device(9), 10);
  static readonly PARENT = new ItemId(Author.deployment(11), 12);
  static readonly RANK = new Rank(
    run(13, 8),
    new Order({ successions: 1, removals: 2 }, 3n, { account: 4, device: 5 }, 6, 0),
    7,
  );

  static span(off: number, len = 1): Span {
    return { run: Chunks.RUN, off, len };
  }

  static text(off: number, text: string): Text {
    return new Text([
      new Seg([{ kind: "inc", inc: 3 }], off, Array.from(text).length, text),
      new Seg(Chunks.RUN, off + 9, 2, "yz"),
    ]);
  }

  static chunk(): Uint8Array {
    const marks = new Marks([
      { start: 0, len: 2, key: "bold", id: 1 },
      { start: 1, len: 3, key: "link", id: 4 },
    ]);
    return new Chunk(3, Chunks.text(1, "héy"), marks, undefined, Chunks.text(20, "k")).encode();
  }

  static list(): Uint8Array {
    const keyed = { id: Chunks.PARENT, value: "x", keyed: Chunks.#slots() };
    return Chunk.list(3, new Text([new Seg(Chunks.RUN, 2, 2, "")]), [
      { id: Chunks.ID, value: VALUE },
      keyed,
    ]).encode();
  }

  static ids(tree: boolean): Uint8Array {
    const { ID: id, PARENT: parent, RANK: rank, RUN } = Chunks;
    const node = (of: ItemId | undefined) => (tree ? new Node(of) : undefined);
    return new Ids(
      14,
      [
        { id, run: RUN, off: 15, node: node(undefined), floor: rank },
        { id: parent, run: RUN, off: 16, node: node(id) },
      ],
      [
        { id, after: { kind: "drop" }, rank },
        { id: parent, after: { kind: "move", run: RUN, off: 17, parent: { kind: "list" } } },
        {
          id: new ItemId(Author.device(18), 19),
          after: { kind: "move", run: RUN, off: 20, parent: { kind: "root" } },
        },
        {
          id: new ItemId(Author.device(21), 22),
          after: { kind: "move", run: RUN, off: 23, parent: { kind: "under", id } },
        },
      ],
      [{ id, key: "k", rank }],
    ).encode();
  }

  static #slots(): Slots {
    return new Slots(24, [
      { name: run(1, 3), value: VALUE },
      { name: run(1, 4), value: "v", floor: Chunks.RANK, strip: true },
      { name: run(2, 2), value: undefined, floor: Chunks.RANK },
    ]);
  }

  static slots(): Uint8Array {
    return Chunks.#slots().encode();
  }

  static values(): Uint8Array {
    return new Values(25, [
      { id: 2, refs: 3, value: true },
      { id: 7, refs: 1, value: VALUE },
    ]).encode();
  }

  static map(): Uint8Array {
    const map = new KeyMap(26, 27, [
      { run: Chunks.RUN, off: 28, len: 2, inc: 29, to: 30 },
      { run: Chunks.RUN, off: 31, len: 1, inc: 32, to: -33 },
    ]);
    return written((out) => map.write(out));
  }

  static router(): Router {
    return new Router([
      { inc: 3, version: 34, chars: 35 },
      { inc: 36, version: 37, chars: 38 },
    ]);
  }

  static state(): Uint8Array {
    const router = written((out) => Chunks.router().write(out));
    const shelf = { version: 39, entries: 40 };
    const shelved = (content: Parameters<typeof Container.shelved>[0]) =>
      Container.shelved(
        content,
        new Index([{ number: 41, first: Chunks.ID, ...shelf }]),
        new Directory([{ number: 42, first: run(43, 3), ...shelf }]),
        new Valued(44, [{ number: 45, first: 46, version: 47 }]),
      );
    const nested = (["list", "keyed", "marks"] as const).map((content) => {
      const directory = shelved(content);
      return {
        address: ["body", content],
        router,
        ...(directory === undefined ? {} : { directory }),
      };
    });
    return new State(router, shelved("list"), Chunks.chunk(), nested).encode();
  }

  static ops(): Op[] {
    const { ID: id, PARENT: parent } = Chunks;
    const spans = [Chunks.span(48, 2), Chunks.span(50)];
    const one = [Chunks.span(51)];
    const items = [{ id, value: VALUE }];
    const own = new ItemId(Author.device(OWN), 52);
    const edits: { [K in Edit["kind"]]: Extract<Edit, { kind: K }> } = {
      assign: { kind: "assign", value: VALUE },
      unset: { kind: "unset" },
      count: { kind: "count", difference: -53 },
      add: { kind: "add", value: "a" },
      remove: { kind: "remove", value: "r" },
      reach: { kind: "reach" },
    };
    const ops: { [K in Op["kind"]]: Extract<Op, { kind: K }> } = {
      insert: { kind: "insert", spans, text: "abc" },
      delete: { kind: "delete", spans },
      mark: { kind: "mark", key: "bold", value: true, spans },
      put: { kind: "put", spans: one, items },
      drop: { kind: "drop", items: new Dropped([id, parent, own]), spans: [] },
      move: { kind: "move", id, spans: one },
      set: { kind: "set", id, key: "k", value: undefined, spans: [] },
      nest: { kind: "nest", parent, spans: one, items },
      hang: { kind: "hang", id: own, parent, spans: one },
      keyed: { kind: "keyed", item: id, path: ["p", "q"], edit: edits.assign, spans: [] },
      ahead: { kind: "ahead", op: { kind: "delete", spans: one }, spans: one },
    };
    return [
      ...Object.values(ops),
      ...Object.values(edits).map((edit): Op => ({ kind: "keyed", path: ["s"], edit, spans: [] })),
    ];
  }

  static edits(): { address: string[]; ops: Op[] }[] {
    return [
      { address: ["body", "text"], ops: Chunks.ops() },
      { address: [], ops: [{ kind: "delete", spans: [Chunks.span(54)] }] },
    ];
  }

  static folds(): Sample {
    const head = { version: { counter: 1, nonce: "0102" }, digest: "0304", folds: undefined };
    const landed = { writer: ALICE.hex, index: 55, counter: 56, ops: Chunks.edits() };
    const entries = Folds.entries([new Chunk(57, Chunks.text(1, "abc"))]);
    const kept = Folds.decode(head).keep(
      {
        digest: "050607",
        next: 58,
        entries,
        whole: true,
        landed: [
          { ...landed, whole: true, rank: Chunks.RANK },
          { ...landed, counter: 59, whole: true },
        ],
      },
      { weight: 1 << 20, room: 1 << 20 },
    );
    if (kept === undefined) throw new Error("the kept fold's sample is past its room");
    return kept;
  }

  static records(): Uint8Array {
    const ops = Chunks.edits();
    return new Records([
      { counter: 60, record: 61, ops },
      { counter: 62, record: 63, ops, correction: ops.slice(1) },
      { counter: 64, record: 65, ops, retracted: true },
    ]).encode(ALICE.hex);
  }

  static correction(): Uint8Array {
    return Addressed.encode(Chunks.edits(), writerTie(ALICE.hex));
  }
}

/** The sequenced log's layouts (docs/spec/fields/log.yaml, Root, Whole). */
class Log {
  static readonly BASE = new Row(ALICE, 1, 2, new Frontier([[BOB, 3]]), []);

  static row(): Row {
    const id = new Id(ALICE, 4);
    const other = new Id(BOB, 5);
    const between = { left: id, right: other };
    const forms: { [K in Form["kind"]]: Extract<Form, { kind: K }> } = {
      insert: { kind: "insert", ...between, side: "left", first: id.add(6), text: "hé" },
      delete: { kind: "delete", first: id, last: id.add(7) },
      mark: { kind: "mark", first: id, last: id.add(8), key: "bold", value: VALUE },
      place: {
        kind: "place",
        parent: other,
        ...between,
        side: "right",
        first: id.add(9),
        values: [VALUE],
      },
      move: {
        kind: "move",
        item: id,
        key: other.add(10),
        parent: undefined,
        ...between,
        side: "right",
      },
      retract: { kind: "retract", items: [id, other] },
      assign: { kind: "assign", key: "k", value: VALUE },
      unset: { kind: "unset", key: "u" },
      add: { kind: "add", value: "a" },
      remove: { kind: "remove", value: "r" },
      count: { kind: "count", diff: -11 },
      cell: { kind: "cell", value: VALUE },
      clear: { kind: "clear" },
    };
    const path = [{ key: "blocks" }, { item: other }];
    const ops = Object.values(forms).map((form): LogOp => ({ path, form }));
    const frontier = new Frontier([
      [ALICE, 12],
      [BOB, 13],
    ]);
    return new Row(ALICE, 14, 15, frontier, ops);
  }

  static view(from: number): ArrayBuffer {
    return new View([
      [ALICE.hex, 2 ** 33 + from],
      [BOB.hex, from + 1],
    ]).bytes;
  }

  /** A fold of every kind, written by one writer and written over by another. */
  static fold(): Uint8Array {
    const kind: Kind = {
      kind: "map",
      fields: [
        ["cell", { kind: "cell" }],
        ["count", { kind: "count" }],
        ["list", { kind: "list", item: { kind: "map", fields: [["body", { kind: "text" }]] } }],
        ["rich", { kind: "rich" }],
        ["set", { kind: "set" }],
        ["tree", { kind: "tree", item: { kind: "value" } }],
      ],
    };
    const mark = { from: 0, key: "bold", to: 2, value: true };
    const values: [Writer, Value][] = [
      [
        ALICE,
        {
          cell: 1,
          count: 2,
          list: [{ body: "ab" }, { body: "cd" }],
          rich: { marks: [mark], text: "héy" },
          set: ["p", "q"],
          tree: [{ t: "n" }],
        },
      ],
      [
        BOB,
        {
          cell: "c",
          count: 5,
          list: [{ body: "ef" }],
          rich: { marks: [{ ...mark, from: 1, value: "red" }], text: "hy" },
          set: ["q", "r"],
          tree: [],
        },
      ],
    ];
    const fold = new Fold(kind, Fold.TOP);
    values.forEach(([writer, value], at) => {
      fold.write(undefined, [writer, 1], [writer, 0], value);
      fold.settle(writer, 1, at + 1);
    });
    return fold.encode();
  }

  static fragment(): string {
    const mark = { key: "bold", stamp: 16, writer: BOB.hex, counter: 17, index: 18, value: VALUE };
    return Fragment.encode(
      [
        {
          first: new Id(ALICE, 19),
          len: 2,
          text: "ab",
          anchor: new Id(BOB, 20),
          side: "left",
          down: true,
          writer: BOB.hex,
          counter: 21,
          rise: 1,
          deleters: [{ writer: ALICE.hex, counter: 22, rise: 1 }],
          marks: [mark],
          page: 0,
          placed: true,
          dead: false,
        },
      ],
      () => true,
      () => false,
    ).body;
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
    const anchor = { length: 7, tip: b };
    const ops: { [K in KeyringOp["op"]]: Extract<KeyringOp, { op: K }> } = {
      root: {
        op: "root",
        name: { kind: "row", table: "t", row: "r", keyed: true },
        member,
        public: recipient,
      },
      add: { op: "add", member, recipient: b, via: [c, a], public: recipient },
      remove: { op: "remove", member },
      key: {
        op: "key",
        id: run(1, 16),
        recipient,
        members: c,
        prev: { nonce, sealed: run(5, 48) },
      },
      pin: { op: "pin", root: a },
      reset: { op: "reset", keep: b, public: recipient },
      named: { op: "named", row: "r" },
      linked: { op: "linked", key: a, nonce, sealed: b, public: recipient },
      labeled: { op: "labeled", nonce, sealed: run(3, 5) },
      succeeds: { op: "succeeds", root: a, length: 1, tip: b, successions: 2, generations: 3 },
      approved: { op: "approved", member: a, proof: b, public: recipient },
      invite: { op: "invite", key: a, recipient },
      invited: {
        op: "invited",
        member: a,
        recipient: b,
        invite: c,
        proof: run(2, 64),
        inviter: anchor,
      },
      anchor: { op: "anchor" },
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
  const row = Log.row();
  const rows = [row.encode()];
  return {
    "fieldLog.row": [row.encode(), Chunks.records()],
    "fieldLog.lead": [row.lead(Log.BASE), row.lead(undefined)],
    "fieldLog.room": [Rooms.framed("team"), Rooms.framed(Rooms.ROOM)],
    "fieldRoots.state": [Log.view(1)],
    "fieldRoots.clocks": [Log.view(2)],
    "fieldRoots.floor": [Log.view(3)],
    "fieldRoots.seeded": [Log.view(4)],
    "fieldRoots.reclaim.deleted": [Log.view(5)],
    "fieldRendered.shown": [Log.view(6)],
    "fieldLists.row": rows,
    "fieldSeeds.bytes": [Log.fold()],
    "fieldSeeded.frontier": [Log.view(7)],
    "ancestry.writer": [ALICE.bytes],
    "ancestry.prior": [ALICE.bytes],
    "ancestry.succeeds": [BOB.bytes],
    "admissions.signer.key": "whole",
    "admissions.slot.seed": "whole",
    "admissions.slot.held.corrections.correction": [Chunks.correction()],
    "admissions.slot.held.keyed.row": rows,
    "admissions.slot.keyed.row": rows,
    "receipts.entries.seed": "whole",
    "receipts.entries.held.corrections.correction": [Chunks.correction()],
    "receipts.entries.held.keyed.row": rows,
    "receipts.entries.keyed.row": rows,
    "contracts.secret": "whole",
    "revisions.value": [Revisions.encoded(VALUE)],
    "chunkHeads.state": [Chunks.state()],
    "chunkHeads.folds": [Chunks.folds()],
    "chunkBodies.chunk": [
      Chunks.chunk(),
      Chunks.list(),
      Chunks.ids(false),
      Chunks.ids(true),
      Chunks.slots(),
      Chunks.values(),
    ],
    "chunkMaps.map": [Chunks.map()],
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
  fieldLog: ["field", "table", "rowId", "writer", "digest", "digest.seed", "wake"],
  fieldClocks: ["field"],
  fieldRoots: [
    "field",
    "counts.sum",
    "folded.writer",
    "reclaim.pinners",
    "containers.entries.id",
    "digest",
  ],
  fieldRendered: ["field"],
  fieldLive: ["field"],
  fieldControl: ["field", "table", "rowId", "name"],
  rowControls: [
    "table",
    "rowId",
    "link.job",
    "link.code",
    "link.message",
    "link.digest",
    "moved.field",
    "moved.name",
  ],
  fieldNodes: ["field", "entries.id"],
  fieldPages: ["field"],
  fieldIds: ["field", "writer"],
  fieldMoves: ["field", "moved.writer"],
  fieldKeys: ["field", "key", "writer"],
  fieldReached: ["field", "writer"],
  fieldLists: ["field"],
  fieldSeeds: ["field"],
  fieldSeeded: ["field"],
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
    "slot.error.reason",
    "slot.fields.field",
    "slot.held.code",
    "slot.held.keyed.field",
    "slot.held.keyed.address",
    "slot.bare.field",
    "slot.bare.digest",
    "slot.births.table",
    "slot.births.rowId",
    "slot.births.digests.name",
    "slot.births.digests.digest",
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
    "entries.error.reason",
    "entries.fields.field",
    "entries.held.code",
    "entries.held.keyed.field",
    "entries.held.keyed.address",
    "entries.bare.field",
    "entries.bare.digest",
    "entries.births.table",
    "entries.births.rowId",
    "entries.births.digests.name",
    "entries.births.digests.digest",
    "entries.keyed.field",
    "entries.keyed.address",
    "forwarded",
  ],
  amends: ["writer", "code", "field"],
  contracts: ["wire", "status.epoch", "handles.remint", "handles.run"],
  denials: ["row", "writer", "field", "code"],
  slices: ["status.table", "status.id", "status.field"],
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
  chunkHosted: ["field"],
  directory: ["key", "principal", "relay", "writer"],
  directoryGone: ["key", "principal"],
  published: ["key", "principal", "name"],
  claims: ["digest", "table", "rowId", "cell", "writer", "claimed"],
  retired: ["writer", "key"],
  keyrings: [
    "root",
    "user",
    "table",
    "row",
    "head",
    "status.key",
    "status.successor",
    "succeeds",
    "hosted",
  ],
  accounts: ["user", "root"],
  entries: ["member", "key", "staged", "after.staged"],
  standings: ["member", "pending.runs.key"],
  stagings: ["key", "device", "account", "base", "tip"],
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

  /** Order keys minted before, between and after one another until every digit but the lowest has led one. */
  static keys(): string[] {
    let keys = [FIRST_KEY];
    for (let round = 0; round < 5; round++)
      keys = [MIN_KEY, ...keys].flatMap((key, at) => [
        ...(key === MIN_KEY ? [] : [key]),
        between(key, keys[at]),
      ]);
    return keys;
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
    const slot = [pathSlot([{ key: "blocks" }, { item: new Id(ALICE, 1) }, { key: "body" }])];
    const taken = [Taken.encode(inserts)];
    const each = [Judged.encode(verdicts).each];
    const keys = Stored.keys();
    return {
      "fieldRoots.counts.slot": slot,
      "fieldRoots.reclaim.slot": slot,
      "fieldRoots.containers.slot": slot,
      "fieldPages.slot": slot,
      "fieldKeys.slot": slot,
      "fieldReached.slot": slot,
      "fieldLists.slot": slot,
      "fieldSeeded.slot": slot,
      "fieldPages.body": [Log.fragment()],
      "fieldRoots.reclaim.after": keys,
      "fieldRoots.moving": keys,
      "fieldRoots.containers.entries.k": keys,
      "fieldNodes.entries.k": keys,
      "fieldPages.k": keys,
      "fieldIds.k": keys,
      "fieldMoves.k": keys,
      "fieldMoves.moved.k": keys,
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
  static lines(): string {
    const bytes = samples();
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

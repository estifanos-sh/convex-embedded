import { Hasher, Hex } from "../lib/digest";
import { Domain, Keyed } from "../lib/domain";
import { hashValue } from "../lib/hash";
import { Writer } from "../lib/writer";
import type { Read } from "./reads";
import { Stream } from "./stream";
import type { QueryRow } from "./query";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

/** The PKCS #8 prefix of an Ed25519 private key's 32-byte seed (RFC 8410). */
const PKCS8 = Uint8Array.of(
  0x30,
  0x2e,
  0x02,
  0x01,
  0x00,
  0x30,
  0x05,
  0x06,
  0x03,
  0x2b,
  0x65,
  0x70,
  0x04,
  0x22,
  0x04,
  0x20,
);
const VERSION = 3;
const ED25519 = { name: "Ed25519" } as const;

/** A row a lease names: read and withheld by version, or returned whole with the fields its
 * handler read. */
interface Leased {
  readonly table: string;
  readonly rowId: string;
}

/**
 * {@link Projected}: what one answer of a replicated query disclosed to its caller, signed by the
 * deployment, so a member's device may cross a room frame's body to a peer exactly where the
 * peer's answer with that body applied is its query over the new state. Its wire form, every
 * number little-endian, `str` and `bytes` a count then the bytes:
 *
 * ```text
 * lease   = body signature:64
 * body    = version:u8=3 key:32 units:32 query:str args:32
 *           count × read     (table:str id:str version:8)
 *           count × stream   (table:str index:str lo:bytes hi:bytes order:u8 untouched:u8
 *                             count × filter:str)
 *           count × returned (table:str id:str count × field:str)
 * ```
 *
 * `key` is the deployment's lease key, Ed25519 from the seed `HMAC(sync/room-lease, capability
 * key)`, which signs `body` and nothing else. `units` is `sha256` under `sync/room-source` of the
 * answer's room part (`Answer.rooms`): the marks and sources it carries are the answer's room
 * state, which a snapshot time would stand for only by making the answer observe time, so
 * Convex's query cache keeps it no longer than a timed one's. `args` is `sha256` under
 * `sync/room-source` of the query's name and its arguments' encoding, a read's `version` the first
 * eight bytes of its value's digest under the same domain. A read is a row the handler read and
 * its answer withheld ({@link Unreturned}), whatever fields it read; a stream is a range read,
 * its bounds whole keys of its index (`IndexKey`, the equality prefix and then the bound),
 * `lo <= key <= hi`, its index (empty for a nested query's, whose index this run did not see, and
 * a search's, whose rows no range bounds) and each filter as convex-js serializes it, in JSON,
 * untouched where the handler made no `get` and no `ownKeys` on the array it was handed before
 * returning, and touched where the read handed none; a returned row lists the top fields its
 * handler read, every one of a row no room table holds.
 */
export class Lease {
  constructor(
    readonly query: string,
    readonly args: unknown,
    readonly units: Uint8Array,
    readonly streams: readonly (Stream | Read)[],
    readonly rows: readonly QueryRow[],
    /** The rows of `rows` the answer returned ({@link Unreturned}, `Answer.disclosed`); every
     * other is a read. */
    readonly returned: ReadonlySet<QueryRow>,
    /** The top fields the run read of each room row, `table\0rowId\0field`, and whether a
     * table is a room table, whose reads alone are counted. */
    readonly read: { fields: ReadonlySet<string>; roomed: (table: string) => boolean },
  ) {}

  /** `units` of an answer's room part. */
  static units(this: void, rooms: Uint8Array): Uint8Array {
    return new Hasher(Domain.ROOM_SOURCE).text("units").bytes(rooms).finish();
  }

  /** The lease's body: what the deployment signs. */
  body(key: Uint8Array): Uint8Array<ArrayBuffer> {
    const reads: (Leased & { version: Uint8Array })[] = [];
    const returned: (Leased & { fields: string[] })[] = [];
    for (const row of this.rows) {
      if (!this.returned.has(row)) {
        const digest = Hex.decode(hashValue(Domain.ROOM_SOURCE, row.fields)) ?? new Uint8Array(8);
        reads.push({ table: row.table, rowId: row.rowId, version: digest.slice(0, 8) });
        continue;
      }
      const prefix = `${row.table}\u0000${row.rowId}\u0000`;
      const fields = Object.keys(row.fields)
        .filter(
          (field) => !this.read.roomed(row.table) || this.read.fields.has(`${prefix}${field}`),
        )
        .sort();
      returned.push({ table: row.table, rowId: row.rowId, fields });
    }
    return Writer.encode((out) => {
      out.byte(VERSION);
      out.raw(key);
      out.raw(this.units);
      out.str(this.query);
      out.raw(
        new Hasher(Domain.ROOM_SOURCE)
          .text(this.query)
          .fixed(Writer.encode((args) => args.value(this.args)))
          .finish(),
      );
      out.count(reads.length);
      for (const { table, rowId, version } of reads) {
        out.str(table);
        out.str(rowId);
        out.raw(version);
      }
      out.count(this.streams.length);
      for (const each of this.streams) {
        const stream = each instanceof Stream ? each : undefined;
        const read = each instanceof Stream ? each.read : each;
        out.str(read.table);
        out.str(stream?.index ?? "");
        out.bytes(stream?.lo ?? new Uint8Array(read.lo));
        out.bytes(stream?.hi ?? new Uint8Array(read.hi));
        out.byte(read.page.order === "asc" ? 0 : 1);
        out.byte(stream?.untouched === true ? 1 : 0);
        out.count(stream?.filters.length ?? 0);
        for (const filter of stream?.filters ?? []) out.str(JSON.stringify(filter));
      }
      out.count(returned.length);
      for (const { table, rowId, fields } of returned) {
        out.str(table);
        out.str(rowId);
        out.count(fields.length);
        for (const field of fields) out.str(field);
      }
    });
  }

  /** The lease signed under the key `caps` derives. */
  async sign(caps: Uint8Array): Promise<ArrayBuffer> {
    const seed = Hasher.keyed(Keyed.ROOM_LEASE, caps).fixed(Uint8Array.of(0)).finish();
    const pkcs8 = new Uint8Array(PKCS8.length + seed.length);
    pkcs8.set(PKCS8);
    pkcs8.set(seed, PKCS8.length);
    const pair = await crypto.subtle.importKey("pkcs8", pkcs8, ED25519, true, ["sign"]);
    const jwk = await crypto.subtle.exportKey("jwk", pair);
    const key = jwk.x === undefined ? new Uint8Array(32) : Lease.#unbase64url(jwk.x);
    const body = this.body(key);
    const signature = new Uint8Array(await crypto.subtle.sign(ED25519, pair, body));
    const out = new Uint8Array(body.length + signature.length);
    out.set(body);
    out.set(signature, body.length);
    return out.buffer;
  }

  static #unbase64url(this: void, text: string): Uint8Array {
    const binary = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
    return Uint8Array.from(binary, (char) => char.charCodeAt(0));
  }
}

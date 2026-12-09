/**
 * `oracle rooms <path>`: the room order's two ports held to one output. `bench-store twin rooms
 * parity <path>` writes, over every seed and probe its rooms world runs under the device's own
 * rule, each header an end took, each landing's marks by scope and each cell's standing reset as
 * the Rust port (`crates/sequence/src/room.rs`) decided them; each line is decided again by the
 * TypeScript port (`src/sequence/room`) and a line the two decide apart is parted
 * (docs/spec/sync/peers.yaml, Ranked, Checked).
 */
import { readFileSync } from "node:fs";

import { Hex } from "../../src/lib/digest";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { Reader } from "../../src/lib/reader";
import { Writer } from "../../src/lib/writer";
import { type Reset, stand } from "../../src/sequence/room/stand";
import { Header } from "../../src/sequence/room/header";
import { Marks } from "../../src/sequence/room/marks";
import { Rank } from "../../src/sequence/room/rank";
import { decodeScope, type Scope } from "../../src/sequence/room/scope";

/** A rank as the parity lines spell it: successions, removals, depth (text), account, device,
 * turn, op. */
function decodeRank(value: unknown): Rank | undefined {
  if (!Array.isArray(value) || value.length !== 7) return undefined;
  const [successions, removals, depth, account, device, turn, op] = value;
  if (
    typeof successions !== "number" ||
    typeof removals !== "number" ||
    typeof depth !== "string" ||
    typeof account !== "number" ||
    typeof device !== "number" ||
    typeof turn !== "number" ||
    typeof op !== "number"
  )
    return undefined;
  return new Rank({ successions, removals }, BigInt(depth), { account, device }, turn, op);
}

function decodeReset(value: unknown): Reset | undefined {
  if (!Array.isArray(value) || value.length !== 2) return undefined;
  const [spelled, absorbed] = value;
  const rank = decodeRank(spelled);
  return rank === undefined || typeof absorbed !== "boolean" ? undefined : { rank, absorbed };
}

/** A scope as the parity lines spell it: its encoding, in hex. */
function decodeSpelled(value: unknown): Scope | undefined {
  const bytes = typeof value === "string" ? Hex.decode(value) : undefined;
  if (bytes === undefined) return undefined;
  const input = new Reader(bytes);
  const scope = decodeScope(input);
  input.finish();
  return scope;
}

function decodeBytes(value: unknown): Uint8Array {
  const bytes = typeof value === "string" ? Hex.decode(value) : undefined;
  if (bytes === undefined)
    throw new EmbeddedInvariantError(`rooms parity: ${String(value)} is not hex`);
  return bytes;
}

const same = (a: Rank | undefined, b: Rank | undefined): boolean =>
  a === undefined || b === undefined ? a === b : a.compare(b) === 0;

export class Rooms {
  #lines = 0;
  #parted: string[] = [];

  constructor(private readonly path: string) {}

  /** Every line decided again; whether none parted. */
  check(): boolean {
    for (const line of readFileSync(this.path, "utf8").split("\n")) {
      if (line === "") continue;
      this.#lines++;
      const parsed: unknown = JSON.parse(line);
      if (typeof parsed !== "object" || parsed === null) {
        this.#parted.push(line);
        continue;
      }
      const record = new Map(Object.entries(parsed));
      const agreed = record.has("header")
        ? this.#header(record)
        : record.has("marks")
          ? this.#marks(record)
          : this.#stand(record);
      if (!agreed) this.#parted.push(line);
    }
    process.stdout.write(
      `rooms parity: ${this.#lines} line(s), ${this.#parted.length} parted${this.#parted.length === 0 ? "" : `; first ${this.#parted[0]?.slice(0, 300)}`}\n`,
    );
    return this.#lines > 0 && this.#parted.length === 0;
  }

  #header(record: Map<string, unknown>): boolean {
    const bytes = decodeBytes(record.get("header"));
    const header = Header.decode(bytes, decodeBytes(record.get("digest")));
    const ranks = record.get("ranks");
    return (
      Hex.encode(header.encode()) === Hex.encode(bytes) &&
      header.depth.toString() === record.get("depth") &&
      header.malformed === record.get("malformed") &&
      Array.isArray(ranks) &&
      ranks.every((rank: unknown, op) => same(decodeRank(rank), header.rank(op)))
    );
  }

  #marks(record: Map<string, unknown>): boolean {
    const bytes = decodeBytes(record.get("marks"));
    const input = new Reader(bytes);
    const marks = Marks.decode(input);
    input.finish();
    const out = new Writer();
    marks.encode(out);
    const asks = record.get("asks");
    const takes = record.get("takes");
    if (Array.isArray(takes)) {
      const taken = new Marks();
      for (const take of takes) {
        if (!Array.isArray(take) || take.length !== 4) return false;
        const [spelled, account, device, turn] = take;
        const scope = decodeSpelled(spelled);
        if (
          scope === undefined ||
          typeof account !== "number" ||
          typeof device !== "number" ||
          typeof turn !== "number"
        )
          return false;
        taken.take(scope, { account, device }, turn);
      }
      const again = new Writer();
      taken.encode(again);
      if (Hex.encode(again.finish()) !== Hex.encode(bytes)) return false;
    }
    return (
      Hex.encode(out.finish()) === Hex.encode(bytes) &&
      Array.isArray(asks) &&
      asks.every((ask: unknown) => {
        if (!Array.isArray(ask) || ask.length !== 5) return false;
        const [spelled, account, device, turn, decided] = ask;
        const scope = decodeSpelled(spelled);
        return (
          scope !== undefined &&
          typeof account === "number" &&
          typeof device === "number" &&
          typeof turn === "number" &&
          marks.decides(scope, { account, device }, turn) === decided
        );
      })
    );
  }

  #stand(record: Map<string, unknown>): boolean {
    const resets = record.get("resets");
    if (!Array.isArray(resets)) return false;
    const decoded = resets.map((reset: unknown) => decodeReset(reset));
    const held = decoded.filter((reset) => reset !== undefined);
    if (held.length !== decoded.length) return false;
    const descending = held.every(
      (reset, at) => at === 0 || (held[at - 1]?.rank.compare(reset.rank) ?? 0) > 0,
    );
    const standing = stand(held);
    return descending && same(standing, decodeRank(record.get("standing")));
  }
}

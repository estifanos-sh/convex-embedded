import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { Block } from "../../src/lib/block";
import { Reader } from "../../src/lib/reader";
import { record } from "../../src/lib/record";
import { Writer } from "../../src/lib/writer";
import { Row } from "../../src/sequence/fold/row";
import { Schema } from "../../src/sequence/schema";

/**
 * What the tamper breaks in each page answer the device receives:
 * - `rows`: its first changed row carried twice, as a deployment carrying a row twice sends it,
 *   which the store refuses as a protocol-integrity failure (a duplicate row or authoritative
 *   projection, `validate_remote_pull` in `crates/storage/src/store/remote.rs`).
 * - `prints`: each `rows` answer's first fingerprint inverted, as a deployment fingerprinting a
 *   row other than the device does, naming a row the device does not hold (`EMBEDDED_DESYNC`,
 *   `PullPage::listed` in `crates/remote/src/pull.rs`); opens and re-runs carry no fingerprints.
 * - `pushes`: each `embedded:push` the device sends never leaves it, as one a socket took and died
 *   with does: the device's session sends it again on its next connection (the `epochs` check).
 * - `unnamed`: nothing is broken; each `embedded:push` that writes and names no epoch is counted
 *   (the `epochs` check).
 * - `{ mutation }`: each call of the deployment's mutation `mutation` never leaves the device, as
 *   `pushes`, and each identity answer the device has taken in is counted beside them (the
 *   `epochs` check).
 * - `answer`: the first answer of an `embedded:push` that Heads a record and names the fields it
 *   waits in never reaches the device, its socket dying with it: the device sends the push
 *   again on its next connection, which the deployment answers from the record's receipt (the
 *   `blocks` check).
 * - `answers`: each answer of an `embedded:push` carries its first record's answer twice, more
 *   answers than its batch carried, which the device's driver refuses as a protocol error, an
 *   answer of the deployment's no reconnect changes (the `terminal` check).
 * - `binds`: the first binding of an uploaded file names a reservation the deployment holds
 *   none of, which it refuses `EMBEDDED_INVALID_ARGUMENT`, and a new reservation cures (the
 *   `stored` check).
 * - `named`: each feed answer and opened snapshot arrives without the lineage pairs it carries
 *   beside its bytes, so the ids its entries introduce stay unnamed until a later entry naming
 *   them carries their pairs (the `minted` check).
 * - `presence`: each field row an `embedded:push` carries leaves without its ops on the field's
 *   presence register, as a modified client sends them (the `removed` check).
 */
export type Breaks =
  | "rows"
  | "prints"
  | "pushes"
  | "unnamed"
  | "answer"
  | "answers"
  | "binds"
  | "named"
  | "presence"
  | { mutation: string };

/**
 * Which side the `mismatch` check builds against another wire contract, `FOREIGN`:
 * - `device`: every contract id the device sends names it, as a device built against another
 *   contract sends, so the deployment answers its identity read `EMBEDDED_PROTOCOL_MISMATCH`; and
 *   every contract id the device receives has this tree's and `FOREIGN` swapped, so the device
 *   reads the deployment's refusal as one built against `FOREIGN` reads it: expecting another
 *   contract, never its own, which a device takes as a reset of the deployment's state.
 * - `deployment`: each identity answer the device receives is the refusal a deployment built
 *   against it answers this device's contract with.
 * - `rotated`: each identity answer the device receives names `FOREIGN` and an epoch of its state
 *   the device never read, as a deployment that accepts no contract of this device's would if it
 *   answered: one rolled forward or back to another build (the `epochs` check).
 * - `unstamped`: each identity answer the device receives names no epoch, as a deployment before
 *   its first stamp answers, so a store replicating it holds none (the `foreign` check).
 */
export type Speaks = "device" | "deployment" | "older" | "rotated" | "unstamped";

/** A query the device added under `FOREIGN`, as it asked it of a deployment of the device's contract. */
export interface Rerun {
  queryId: number;
  udfPath: string;
  args: unknown;
}

/** A wire contract no build of this tree speaks. */
export const FOREIGN = "0".repeat(64);

/**
 * A fault in the frames the deployment sends, for the `refused` and `withheld` checks, and the
 * order of the `reset` check's (`late`, an order a deployment may send in). No
 * deployment answers so, and no value a deployment holds makes the store refuse a page, so only a
 * fault reaches that path. Shipped code never reaches this file.
 */
export class Tamper {
  breaks: Breaks | null = null;
  speaks: Speaks | null = null;
  /**
   * Whether each refusal of a reset (`EMBEDDED_PROTOCOL_MISMATCH` answering a mutation) reaches the
   * device only after the identity answer that the reset ended, as Convex may send them: a failed
   * mutation's answer and a transition are sent apart, so a refusal computed before the reset's
   * last slice can arrive after the transition that slice caused.
   */
  late = false;
  /**
   * A marker that fails the push calls carrying it, for the `untyped` check: a push batch of more
   * than one record, or of a record naming the marker, goes with an argument its validator
   * refuses, so Convex fails the call untyped, writing nothing. The first is a failure that is no
   * record's run (as a fold of the call's records that threw was), the second one that is the
   * marked record's. A record's own run never fails its call untyped: Convex hands a nested call's
   * limit or throw to the push, which refuses that record typed.
   */
  poison: string | null = null;
  throws = false;
  uploads: string | null = null;
  #tampered = 0;
  readonly #reaching: { count: number; resolve: () => void }[] = [];
  /** `answer` lost its one answer. */
  private lostOne = false;
  /** `binds` refused its one binding. */
  private refusedBind = false;
  /** An identity answer arrived in a transition whose last chunk has not (`delivered`). */
  private identifying = false;
  /** The query id the device last read its identity under. */
  private identity: number | undefined;
  /** The queries added under `FOREIGN`, which a deploy runs again. */
  private readonly added = new Map<number, Rerun>();
  /** The end version of the last transition the device received. */
  private version: unknown;

  /**
   * A deploy that brings the deployment to this device's contract, as `mismatch` meets one: no
   * side speaks another contract from now on, and the transition a deploy sends, which this
   * answers for the device to receive: `answer` for its identity read and `reruns`, those held
   * under `FOREIGN`, as Convex re-runs every subscribed query on a deploy and sends the ones whose
   * answer moved. It stands at the version the device last received, as no write moved the
   * deployment's, so the deployment's next transition still starts where the device stands; none
   * before the device read its identity.
   */
  deploy(answer: unknown, reruns: { queryId: number; value: unknown }[]): string | undefined {
    this.speaks = null;
    if (this.identity === undefined || this.version === undefined) return undefined;
    this.tampered += 1;
    return JSON.stringify({
      type: "Transition",
      startVersion: this.version,
      endVersion: this.version,
      modifications: [{ queryId: this.identity, value: answer }, ...reruns].map(
        ({ queryId, value }) => ({
          type: "QueryUpdated",
          queryId,
          value,
          logLines: [],
          journal: null,
        }),
      ),
    });
  }

  /** The frames altered or held back. */
  get tampered(): number {
    return this.#tampered;
  }

  set tampered(count: number) {
    this.#tampered = count;
    for (const waiting of this.#reaching.splice(0)) {
      if (count >= waiting.count) waiting.resolve();
      else this.#reaching.push(waiting);
    }
  }

  /** Resolves once `count` frames have been altered or held back. */
  reaches(count: number): Promise<void> {
    if (this.#tampered >= count) return Promise.resolve();
    return new Promise((resolve) => this.#reaching.push({ count, resolve }));
  }

  /** The queries a deploy runs again for the device. */
  rerun(): Rerun[] {
    return [...this.added.values()];
  }

  /** `text` as the deployment receives it, or nothing when it never leaves the device. */
  sent(text: string): string | undefined {
    this.identity = identified(text) ?? this.identity;
    if (this.poison !== null) return this.poisoned(text, this.poison);
    if (this.breaks === "pushes" && pushes(text)) {
      this.tampered += 1;
      return undefined;
    }
    if (this.breaks === "unnamed" && unnamed(text)) this.tampered += 1;
    if (this.breaks === "presence" && pushes(text)) {
      const frame: unknown = JSON.parse(text);
      if (unpresent(frame)) {
        this.tampered += 1;
        return JSON.stringify(frame);
      }
    }
    if (this.breaks === "binds" && !this.refusedBind) {
      const frame = record(JSON.parse(text));
      const args = Array.isArray(frame?.args) ? record(frame.args[0]) : undefined;
      const request = record(args?.request);
      if (pushes(text) && request?.kind === "uploaded") {
        this.refusedBind = true;
        this.tampered += 1;
        return JSON.stringify({
          ...frame,
          args: [{ ...args, request: { ...request, localStorageId: "unreserved" } }],
        });
      }
    }
    if (typeof this.breaks === "object" && this.breaks !== null && "mutation" in this.breaks) {
      const frame = record(JSON.parse(text));
      if (frame?.type === "Mutation" && frame.udfPath === this.breaks.mutation) {
        this.tampered += 1;
        return undefined;
      }
    }
    if (this.speaks !== "device") return text;
    this.adding(text);
    if (!text.includes("contractId")) return text;
    const frame: unknown = JSON.parse(text);
    if (!foreign(frame)) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  /** `text` as the device receives it. */
  frame(text: string): string {
    if (this.uploads !== null && text.includes("uploadUrl")) {
      const frame = record(JSON.parse(text));
      const result = record(frame?.result);
      if (frame?.type === "MutationResponse" && typeof result?.uploadUrl === "string") {
        this.tampered += 1;
        return JSON.stringify({
          ...frame,
          result: {
            ...result,
            uploadUrl: `${this.uploads}${encodeURIComponent(result.uploadUrl)}`,
          },
        });
      }
    }
    if (text.includes('"Transition"')) {
      const frame = record(JSON.parse(text));
      if (frame?.type === "Transition") this.version = frame.endVersion;
    }
    if (this.speaks === "deployment" || this.speaks === "older") return this.refuse(text);
    if (this.speaks === "device") return this.swap(text);
    if (this.speaks === "rotated") return this.rotate(text);
    if (this.speaks === "unstamped") return this.unstamp(text);
    const breaks = this.breaks;
    if (breaks === "answers") return this.doubled(text);
    if (breaks === "named") return this.unpaired(text);
    if (
      breaks === null ||
      breaks === "pushes" ||
      breaks === "unnamed" ||
      breaks === "answer" ||
      breaks === "binds"
    )
      return text;
    if (typeof breaks === "object" && "mutation" in breaks) return text;
    const frame: unknown = JSON.parse(text);
    if (!this.alter(frame)) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  /** Whether `text`, received, is the answer `answer` loses: the first, and only once. */
  lost(text: string): boolean {
    if (this.breaks !== "answer" || this.lostOne) return false;
    const frame = record(JSON.parse(text));
    if (frame?.type !== "MutationResponse" || frame.success !== true) return false;
    const answers = record(frame.result)?.answers;
    if (!Array.isArray(answers) || !answers.some(headed)) return false;
    this.lostOne = true;
    this.tampered += 1;
    return true;
  }

  /**
   * `text` reached the device: under `{ mutation }`, each identity answer is counted once the
   * device has taken in the whole transition carrying it, its last chunk when Convex chunked it.
   */
  delivered(text: string): void {
    const breaks = this.breaks;
    if (typeof breaks !== "object" || breaks === null || !("mutation" in breaks)) return;
    this.identifying ||= new RegExp(`contractId(\\\\?"):\\1${CURRENT_WIRE_CONTRACT_ID}`).test(text);
    const frame = record(JSON.parse(text));
    const whole =
      frame?.type === "Transition" ||
      (frame?.type === "TransitionChunk" &&
        Number(frame.partNumber) + 1 === Number(frame.totalParts));
    if (!this.identifying || !whole) return;
    this.identifying = false;
    this.tampered += 1;
  }

  /** The frames to hand the device on receiving `text`, in order, holding back in `withheld`. */
  order(text: string, withheld: string[]): string[] {
    if (this.breaks === "named") return this.joined(text, withheld);
    if (!this.late) return [text];
    const frame = record(JSON.parse(text));
    if (
      frame?.type === "MutationResponse" &&
      frame.success === false &&
      record(frame.errorData)?.code === "EMBEDDED_PROTOCOL_MISMATCH"
    ) {
      this.tampered += 1;
      withheld.push(text);
      return [];
    }
    if (withheld.length === 0 || !ended(frame)) return [text];
    return [text, ...withheld.splice(0)];
  }

  /** A chunked transition is unpaired whole, at its last chunk. */
  private joined(text: string, withheld: string[]): string[] {
    const frame = record(JSON.parse(text));
    if (frame?.type !== "TransitionChunk") return [text];
    withheld.push(String(frame.chunk));
    if (Number(frame.partNumber) + 1 < Number(frame.totalParts)) return [];
    return [this.unpaired(withheld.splice(0).join(""))];
  }

  private unpaired(text: string): string {
    if (!text.includes('"named"') && !text.includes('"opened"')) return text;
    const frame: unknown = JSON.parse(text);
    if (!unpair(frame)) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  private doubled(text: string): string {
    const frame = record(JSON.parse(text));
    const result = record(frame?.result);
    const answers = result?.answers;
    if (frame?.type !== "MutationResponse" || frame.success !== true) return text;
    if (result === undefined || !Array.isArray(answers) || answers.length === 0) return text;
    this.tampered += 1;
    return JSON.stringify({ ...frame, result: { ...result, answers: [answers[0], ...answers] } });
  }

  /** `text`, or the push batch it carries with an argument no validator admits (`poison`). */
  private poisoned(text: string, poison: string): string {
    const frame = record(JSON.parse(text));
    const args = Array.isArray(frame?.args) ? record(frame.args[0]) : undefined;
    const request = record(args?.request);
    const records = request?.records;
    if (frame?.type !== "Mutation" || request?.kind !== "batch" || !Array.isArray(records))
      return text;
    const named = records.some((pushed) =>
      JSON.stringify(record(pushed)?.a ?? null).includes(poison),
    );
    if (records.length < 2 && !named) return text;
    this.tampered += 1;
    if (this.throws)
      return JSON.stringify({
        ...frame,
        args: [{ ...args, request: { ...request, replicaId: "not-a-replica" } }],
      });
    return JSON.stringify({ ...frame, args: [{ ...args, poisoned: true }] });
  }

  /** Notes the queries `text` adds or removes, a connection's own ids starting over at each `Connect`. */
  private adding(text: string): void {
    const frame = record(JSON.parse(text));
    if (frame?.type === "Connect") this.added.clear();
    if (frame?.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return;
    for (const modification of frame.modifications) {
      const change = record(modification);
      if (typeof change?.queryId !== "number") continue;
      if (change.type === "Remove") this.added.delete(change.queryId);
      else if (
        change.type === "Add" &&
        change.queryId !== this.identity &&
        typeof change.udfPath === "string" &&
        JSON.stringify(change.args).includes("contractId")
      )
        this.added.set(change.queryId, {
          queryId: change.queryId,
          udfPath: change.udfPath,
          args: change.args,
        });
    }
  }

  /** `text` with this tree's wire contract and `FOREIGN` named in each other's place. */
  private swap(text: string): string {
    if (!text.includes(CURRENT_WIRE_CONTRACT_ID) && !text.includes(FOREIGN)) return text;
    this.tampered += 1;
    return text.replace(new RegExp(`${CURRENT_WIRE_CONTRACT_ID}|${FOREIGN}`, "g"), (id) =>
      id === FOREIGN ? CURRENT_WIRE_CONTRACT_ID : FOREIGN,
    );
  }

  /**
   * `text` with each identity answer it carries naming `FOREIGN` and an epoch never read. A
   * store's first transition carries its held pages beside the answer, which Convex sends in
   * chunks of the transition's text, so the answer is rewritten in the text, quoted or escaped.
   */
  private rotate(text: string): string {
    const named = new RegExp(`contractId(\\\\?"):\\1${CURRENT_WIRE_CONTRACT_ID}\\1`, "g");
    if (!named.test(text)) return text;
    this.tampered += 1;
    const epoch = /epoch(\\?"):(null|\{[^}]*\})/g;
    return text
      .replace(named, (_, quote: string) => `contractId${quote}:${quote}${FOREIGN}${quote}`)
      .replace(
        epoch,
        (_, quote: string) =>
          `epoch${quote}:{${quote}id${quote}:${quote}rotated${quote},${quote}first${quote}:false}`,
      );
  }

  /** `text` with each identity answer it carries naming no epoch, quoted or escaped as `rotate`. */
  private unstamp(text: string): string {
    if (!text.includes(CURRENT_WIRE_CONTRACT_ID)) return text;
    const epoch = /epoch(\\?"):\{[^}]*\}/g;
    if (!epoch.test(text)) return text;
    this.tampered += 1;
    return text.replace(epoch, (_, quote: string) => `epoch${quote}:null`);
  }

  /** `text` with each identity answer it carries the refusal a deployment of `FOREIGN` answers. */
  private refuse(text: string): string {
    const frame = record(JSON.parse(text));
    const modifications = frame?.modifications;
    if (frame?.type !== "Transition" || !Array.isArray(modifications)) return text;
    let found = false;
    frame.modifications = modifications.map((modification: unknown) => {
      const fields = record(modification);
      const value = record(fields?.value);
      if (fields?.type !== "QueryUpdated" || typeof value?.contractId !== "string") {
        return modification;
      }
      if (!("deployment" in value)) return modification;
      found = true;
      if (this.speaks === "older") {
        return {
          type: "QueryFailed",
          queryId: fields.queryId,
          errorMessage:
            "ArgumentValidationError: Object contains extra field `contractIds` that is not in the validator.",
          logLines: [],
          journal: null,
        };
      }
      const message = "Embedded identity request has no supported wire contract.";
      return {
        type: "QueryFailed",
        queryId: fields.queryId,
        errorMessage: message,
        logLines: [],
        journal: null,
        errorData: {
          code: "EMBEDDED_PROTOCOL_MISMATCH",
          expected: [FOREIGN],
          message,
          received: [CURRENT_WIRE_CONTRACT_ID],
        },
      };
    });
    if (!found) return text;
    this.tampered += 1;
    return JSON.stringify(frame);
  }

  /** Breaks each page answer `value` holds; whether it held one. */
  private alter(value: unknown): boolean {
    if (Array.isArray(value)) {
      let found = false;
      for (const item of value) found = this.alter(item) || found;
      return found;
    }
    const fields = record(value);
    if (fields === undefined) return false;
    const listed = fields.changes;
    if (Array.isArray(fields.files) && Array.isArray(listed) && listed.length > 0) {
      if (this.breaks === "rows") {
        listed.push(listed[0]);
        return true;
      }
      const prints = record(fields.fingerprints)?.$bytes;
      if (typeof prints !== "string" || prints.length === 0) return false;
      const bytes = Buffer.from(prints, "base64");
      for (let at = 0; at < 8; at++) bytes[at] = (bytes[at] ?? 0) ^ 0xff;
      fields.fingerprints = { $bytes: bytes.toString("base64") };
      return true;
    }
    let found = false;
    for (const field of Object.values(fields)) found = this.alter(field) || found;
    return found;
  }
}

/** A carried snapshot's pairs are inside its answer's packed bytes, a feed answer's in its JSON. */
function unpair(value: unknown): boolean {
  if (Array.isArray(value)) return value.map(unpair).some(Boolean);
  const fields = record(value);
  if (fields === undefined) return false;
  let found = false;
  for (const [key, item] of Object.entries(fields)) {
    const pairs =
      key === "named" &&
      Array.isArray(item) &&
      item.length > 0 &&
      item.every((pair) => record(pair)?.lineage !== undefined);
    if (pairs) fields[key] = [];
    const encoded = key === "opened" ? record(item)?.$bytes : undefined;
    if (typeof encoded === "string") {
      const packed = unpacked(Uint8Array.from(Buffer.from(encoded, "base64")));
      if (packed !== undefined) {
        fields[key] = { $bytes: Buffer.from(packed).toString("base64") };
        found = true;
      }
      continue;
    }
    found = pairs || unpair(item) || found;
  }
  return found;
}

/** An answer's carried snapshots (`Carried`) packed again without their pairs, if any named one. */
function unpacked(packed: Uint8Array): Uint8Array | undefined {
  const reader = new Reader(packed);
  const places: number[] = [];
  for (let count = reader.count(); count > 0; count--) places.push(reader.count());
  const size = Number(reader.u64());
  const raw = new Reader(inflated(reader.rest, size));
  let found = false;
  const snapshots = Writer.encode((out) => {
    for (let left = places.length; left > 0; left--) {
      const marked = raw.bool();
      out.bool(marked);
      if (marked) out.bytes(raw.bytes());
      out.bytes(raw.bytes());
      out.bytes(raw.bytes());
      const pages = raw.count();
      out.count(pages);
      for (let page = 0; page < pages; page++) out.bytes(raw.bytes());
      const named = raw.count();
      for (let pair = 0; pair < named * 3; pair++) raw.str();
      found ||= named > 0;
      out.count(0);
    }
  }, size);
  if (!found) return undefined;
  return Writer.encode((out) => {
    out.count(places.length);
    for (const place of places) out.count(place);
    out.count(snapshots.length);
    out.raw(Block.encode(snapshots));
  });
}

/** The `size` bytes LZ4 block `block` holds. */
function inflated(block: Uint8Array, size: number): Uint8Array {
  const out = new Uint8Array(size);
  let at = 0;
  let written = 0;
  const more = (count: number) => {
    if (count < 15) return count;
    let byte = 255;
    while (byte === 255) {
      byte = block[at++] ?? 0;
      count += byte;
    }
    return count;
  };
  while (at < block.length) {
    const token = block[at++] ?? 0;
    const literals = more(token >> 4);
    out.set(block.subarray(at, at + literals), written);
    at += literals;
    written += literals;
    if (at >= block.length) break;
    const distance = (block[at] ?? 0) | ((block[at + 1] ?? 0) << 8);
    at += 2;
    for (let left = more(token & 15) + 4; left > 0; left--) {
      out[written] = out[written - distance] ?? 0;
      written += 1;
    }
  }
  return out;
}

/** Whether `frame` is a transition carrying an identity answer that names no reset. */
function ended(frame: Record<string, unknown> | undefined): boolean {
  const modifications = frame?.modifications;
  if (frame?.type !== "Transition" || !Array.isArray(modifications)) return false;
  return modifications.some((modification: unknown) => {
    const fields = record(modification);
    const value = record(fields?.value);
    return (
      fields?.type === "QueryUpdated" &&
      value !== undefined &&
      "deployment" in value &&
      "contractId" in value &&
      !("resetting" in value)
    );
  });
}

/** The query id `text` adds an identity read under, if it does. */
function identified(text: string): number | undefined {
  if (!text.includes("identity")) return undefined;
  const frame = record(JSON.parse(text));
  if (frame?.type !== "ModifyQuerySet" || !Array.isArray(frame.modifications)) return undefined;
  let found: number | undefined;
  for (const modification of frame.modifications) {
    const change = record(modification);
    const args = Array.isArray(change?.args) ? record(change.args[0]) : undefined;
    if (change?.type !== "Add" || change.udfPath !== "embedded:pull") continue;
    if (record(args?.request)?.kind === "identity" && typeof change.queryId === "number")
      found = change.queryId;
  }
  return found;
}

/** Drops each op on a field's presence register from the field rows `value` holds; whether one held any. */
function unpresent(value: unknown): boolean {
  if (Array.isArray(value)) return value.map(unpresent).some(Boolean);
  const fields = record(value);
  if (fields === undefined) return false;
  const encoded = record(fields.row)?.$bytes;
  if (typeof fields.field === "string" && typeof encoded === "string") {
    const row = Row.decode(Uint8Array.from(Buffer.from(encoded, "base64")));
    const ops = row.ops.filter(({ path }) => !Schema.present(path));
    if (ops.length === row.ops.length) return false;
    const kept = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
    fields.row = { $bytes: Buffer.from(kept.encode()).toString("base64") };
    return true;
  }
  return Object.values(fields).map(unpresent).some(Boolean);
}

/** Whether `text` is a call of `embedded:push`. */
function pushes(text: string): boolean {
  const frame = record(JSON.parse(text));
  return frame?.type === "Mutation" && frame.udfPath === "embedded:push";
}

/** Whether `text` is a call of `embedded:push` that writes and names no epoch. */
function unnamed(text: string): boolean {
  const frame = record(JSON.parse(text));
  const args = Array.isArray(frame?.args) ? record(frame.args[0]) : undefined;
  const request = record(args?.request);
  return (
    pushes(text) &&
    typeof request?.kind === "string" &&
    ["batch", "upload", "uploaded", "open", "close"].includes(request.kind) &&
    !("epoch" in request)
  );
}

/** Names `FOREIGN` for every contract id `value` holds; whether it held one. */
function foreign(value: unknown): boolean {
  if (Array.isArray(value)) {
    let found = false;
    for (const item of value) found = foreign(item) || found;
    return found;
  }
  const fields = record(value);
  if (fields === undefined) return false;
  let found = false;
  for (const [key, field] of Object.entries(fields)) {
    if (key === "contractId" && typeof field === "string") {
      fields[key] = FOREIGN;
      found = true;
    } else if (key === "contractIds" && Array.isArray(field)) {
      fields[key] = [FOREIGN];
      found = true;
    } else found = foreign(field) || found;
  }
  return found;
}

/** Whether `answer`, one record's of a push, Heads it and names the fields it waits in. */
function headed(answer: unknown): boolean {
  const fields = record(answer);
  return fields?.outcome === "head" && Array.isArray(fields.fields) && fields.fields.length > 0;
}

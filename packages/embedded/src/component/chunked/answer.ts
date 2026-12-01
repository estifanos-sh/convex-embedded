/**
 * What a device and a settle read of a chunked field, each a query that writes nothing:
 *
 * - the chunk answer (build5.md §2.3, §2.4): the control's version, the row's version and digest it
 *   read, the digest of the value the field was born from, and the chunks that differ from the
 *   device's version, adopted per `adopt(control version, row value)`, or "no control" for an
 *   unstarted field;
 * - the status of a (writer, field): its first own row by `first()` on `by_own`, so Convex records
 *   the range only to that row and a later row of the field re-runs nothing (build5.md §3, wfold.md
 *   6a): the row's first counter, and the last a narrowed fold folded of it;
 * - a writer's markers, one range by writer;
 * - the settle's driving read: the control's owner chain and the oldest unfolded row, on a stale
 *   snapshot.
 */
import type { Value } from "convex/values";

import type { Raw, Unlanded } from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Sealed } from "../../../../../docs/spec/sync/reclaim.yaml";

import type { Kind } from "../../sequence/schema";
import { Field, type Stored } from "./field";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc } from "../server";
import { Records } from "./records";
import type { Reads } from "./store";
import { type Cursor, UNFOLDED, type Version, sameVersion, digest } from "./version";

export type Chunks =
  | { readonly kind: "unstarted" }
  | {
      readonly kind: "started";
      readonly control: Version;
      /**
       * The digest of the value the field's first state was born from, by which a device whose
       * seed was taken from another value refuses the records keyed on it ({@link Unlanded}).
       */
      readonly seed: string;
      readonly row: { readonly version?: Version; readonly digest: string };
      readonly router: Uint8Array;
      /** The root's id index or directory, beside its router. */
      readonly directory?: Uint8Array;
      /** Each nested container's router and directory, by its address. */
      readonly nested: readonly Nested[];
      /** Every document of its containers whose version is past the device's: chunks, index
       * chunks and keyed chunks alike, each by its number. */
      readonly chunks: readonly { readonly inc: number; readonly chunk: Uint8Array }[];
      /** The re-key maps of incarnations the router no longer holds, for a device past them. */
      readonly maps: readonly Uint8Array[];
      /** The asking writer's index in the field's dictionary, once a fold gave it one. */
      readonly own?: number;
      /** What each member writer the asker named answers on the chunks' own snapshot, as its
       * status query does: its status, the push its admission is decided through and its index
       * in the field's dictionary ({@link Indexed}). */
      readonly members?: readonly Member[];
      /** The asking writer's status on the chunks' own snapshot, null where every row of its is
       * folded into them: the device forgets a pending record by it on landing the chunks. */
      readonly status?: Status | null;
      /** Whether the answer adopted an outside write. */
      readonly adopted: boolean;
      /** The row's value a field marked raw holds, in place of its chunks ({@link Raw}). */
      readonly raw?: Value;
    };

export interface Member {
  readonly writer: string;
  readonly status: Status | null;
  readonly ready?: number;
  readonly index?: number;
}

/** A member the answer names: its `ready` is not the field's, so a call reads it once. */
export interface Asked {
  readonly writer: string;
  readonly ready: number | undefined;
}

export interface Nested {
  readonly address: readonly string[];
  readonly router: Uint8Array;
  readonly directory?: Uint8Array;
}

export interface Status {
  readonly counter: number;
  readonly through?: number;
}

export interface Driving {
  readonly control?: {
    readonly job?: string;
    readonly bound?: bigint;
    readonly cursor: Cursor;
    readonly table: string;
    readonly rowId: string;
    readonly name: string;
    readonly wedge?: { readonly code: string; readonly digest: string };
  };
  readonly oldest?: { readonly ts: bigint; readonly wake?: string; readonly seq: number };
  readonly snapshot: bigint;
}

export class Answers {
  constructor(private readonly reads: Reads) {}

  /** `version`: the device's control version, absent for a device holding at most the field's
   * seed, whose records keyed against it take every re-key map. A version is an identity, so a
   * device whose counter is not behind the control's takes every chunk. `read`: the control as
   * the caller's transaction wrote it, read here when not given. */
  async chunks(
    field: string,
    kind: Kind,
    value: Value,
    entry: Version | undefined,
    version?: Version,
    writer?: string,
    members: readonly Asked[] = [],
    read?: Stored,
  ): Promise<Chunks> {
    const held = await Field.open(this.reads, field, kind, read);
    if (held === undefined) return { kind: "unstarted" };
    const control = held.control;
    const adopted = (await held.adopted(value)).length > 0;
    const raw = held.raw;
    const since =
      version === undefined || adopted || version.counter >= control.version.counter
        ? -1
        : version.counter;
    const chunks: { inc: number; chunk: Uint8Array }[] = [];
    const nested: Nested[] = [];
    const [root, ...parts] = held.parts.map((part) => part.container);
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    for (const [at, container] of [root, ...parts].entries()) {
      if (at > 0) {
        const shelves = container.shelves;
        nested.push({
          address: held.parts[at]?.address ?? [],
          router: container.routed(),
          ...(shelves === undefined ? {} : { directory: shelves }),
        });
      }
      if (raw || (sameVersion(version, control.version) && !adopted)) continue;
      for (const each of container.router.entries)
        if (each.version > since)
          chunks.push({ inc: each.inc, chunk: await container.document(each.inc, "chunk") });
      if (container.content === "tree" || container.content === "list")
        for (const shelf of container.index.shelves)
          if (shelf.version > since)
            chunks.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "ids"),
            });
      if (container.content === "keyed")
        for (const shelf of container.directory.shelves)
          if (shelf.version > since)
            chunks.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "slots"),
            });
      if (container.content === "marks")
        for (const shelf of container.valued.shelves)
          if (shelf.version > since)
            chunks.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "slots"),
            });
    }
    const directory = root.shelves;
    const routed = new Set(
      [root, ...parts].flatMap((container) => container.router.entries.map(({ inc }) => inc)),
    );
    const maps =
      raw || sameVersion(version, control.version)
        ? []
        : (await this.reads.maps(field))
            .filter(({ inc }) => !routed.has(inc))
            .map(({ map }) => new Uint8Array(map));
    const own = writer === undefined ? undefined : (await this.reads.name(field, writer))?.index;
    const named: Member[] = [];
    for (const { writer: member, ready } of members) {
      const index = await this.index(field, member);
      named.push({
        writer: member,
        status: (await this.status(member, field)) ?? null,
        ...(ready === undefined ? {} : { ready }),
        ...(index === undefined ? {} : { index }),
      });
    }
    const status = writer === undefined ? undefined : ((await this.status(writer, field)) ?? null);
    return {
      kind: "started",
      control: control.version,
      seed: control.seed,
      maps,
      ...(own === undefined ? {} : { own }),
      ...(named.length === 0 ? {} : { members: named }),
      ...(status === undefined ? {} : { status }),
      row: { ...(entry === undefined ? {} : { version: entry }), digest: digest(value) },
      router: Field.router(held.router),
      ...(directory === undefined ? {} : { directory }),
      nested,
      chunks,
      adopted,
      ...(raw ? { raw: value } : {}),
    };
  }

  async status(writer: string, field: string): Promise<Status | undefined> {
    const row = await this.reads.status(field, writer);
    if (row === null) return undefined;
    const counter = Records.decode(row.records, row.writer).first;
    return row.through === undefined ? { counter } : { counter, through: row.through };
  }

  /** The push through which the writer's admission is decided, none before its first. */
  async ready(writer: string): Promise<number | undefined> {
    return (await this.admitted(writer))?.ready;
  }

  /** The push through which the writer's admission is decided and the least clock its next
   * record may mint from ({@link Ahead}), none before its first. */
  async admitted(writer: string): Promise<{ ready: number; clock: number } | undefined> {
    const admission = await this.reads.admission(writer);
    if (admission === null || admission.readyThrough < 0) return undefined;
    return { ready: admission.readyThrough, clock: admission.clock };
  }

  /** The writer's admission as its markers read answers it: the push through which it is decided
   * and the least clock its next record may mint from ({@link Ahead}), none before its first, and
   * whether the deployment sealed it, admitting nothing more of it ({@link Sealed}). */
  async standing(writer: string): Promise<{ ready?: number; clock?: number; sealed?: true }> {
    const admission = await this.reads.admission(writer);
    if (admission === null) return {};
    return {
      ...(admission.readyThrough < 0
        ? {}
        : { ready: admission.readyThrough, clock: admission.clock }),
      ...(admission.sealed === true ? { sealed: true } : {}),
    };
  }

  /** {@link Sealed}: whether the deployment sealed the writer. */
  async sealed(writer: string): Promise<boolean> {
    return (await this.reads.admission(writer))?.sealed === true;
  }

  /** The index the field's dictionary gives the writer, none before its first fold there. */
  async index(field: string, writer: string): Promise<number | undefined> {
    return (await this.reads.name(field, writer))?.index;
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.reads.markers(writer);
  }

  async driving(field: string): Promise<Driving> {
    const control = await this.reads.head(field);
    const oldest = await this.reads.oldest(field, control?.cursor ?? UNFOLDED);
    const out: {
      control?: Driving["control"];
      oldest?: Driving["oldest"];
      snapshot: bigint;
    } = { snapshot: this.reads.snapshot };
    if (control !== null) {
      const bound = typeof control.bound === "bigint" ? control.bound : undefined;
      out.control = {
        ...(control.job === undefined ? {} : { job: control.job }),
        ...(bound === undefined ? {} : { bound }),
        cursor: control.cursor,
        table: control.table,
        rowId: control.rowId,
        name: control.name,
        ...(control.wedge === undefined ? {} : { wedge: control.wedge }),
      };
    }
    if (oldest !== null && typeof oldest.ts === "bigint")
      out.oldest = {
        ts: oldest.ts,
        seq: oldest.seq,
        ...(oldest.wake === undefined ? {} : { wake: oldest.wake }),
      };
    return out;
  }
}

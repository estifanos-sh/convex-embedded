/** {@link Reseeded} {@link Slice} */
import type { Value } from "convex/values";

import type {
  Flipped,
  Follow,
  Raw,
  Repointed,
  Reseeded,
  Slice,
  Unlanded,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed, Placed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Sealed } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";

import type { Kind } from "../../sequence/schema";
import { Field, type Stored } from "./field";
import { EmbeddedInvariantError } from "../../lib/error";
import type { Doc } from "../server";
import { type Folded, Folds } from "./folds";
import type { ConvexReads } from "./reads";
import { Records } from "./records";
import { sameAddress } from "./store";
import { FIRST, type Version, sameVersion, unseeded } from "./version";

interface Named {
  readonly control: Version;
  /** {@link Unlanded} */
  readonly seed: string;
  /** {@link Flipped} */
  readonly seeded?: Version;
  readonly row: { readonly version?: Version; readonly digest: string };
  readonly own?: number;
  /** {@link Indexed} */
  readonly members?: readonly Member[];
  readonly status?: Status | null;
}

export type Chunks =
  | { readonly kind: "unstarted" }
  | (Named & { readonly kind: "followed"; readonly folds: readonly Folded[] })
  | (Named & {
      readonly kind: "started";
      readonly router: Uint8Array;
      readonly directory?: Uint8Array;
      readonly nested: readonly Nested[];
      readonly chunks: readonly { readonly inc: number; readonly chunk: Uint8Array }[];
      readonly maps: readonly Uint8Array[];
      /** {@link Floor} */
      readonly retired?: number;
      /** {@link Reseeded} */
      readonly adopted: boolean;
      /** {@link Raw} */
      readonly raw?: Value;
    });

export interface Member {
  readonly writer: string;
  readonly status: Status | null;
  readonly ready?: number;
  readonly index?: number;
  /** {@link Placed} */
  readonly folded?: number;
}

export interface Asked {
  readonly writer: string;
  readonly ready: number | undefined;
}

export interface Nested {
  readonly address: readonly string[];
  readonly router: Uint8Array;
  readonly directory?: Uint8Array;
  /** {@link Composed} */
  readonly docs?: readonly { readonly inc: number; readonly chunk: Uint8Array }[];
  /** {@link Composed} */
  readonly maps?: readonly Uint8Array[];
}

export interface Status {
  readonly counter: number;
  readonly through?: number;
}

export class Answers {
  constructor(private readonly reads: ConvexReads) {}

  /** {@link Repointed}, {@link Reseeded}, {@link Follow} */
  async chunks(
    field: string,
    kind: Kind,
    value: Value,
    entry: Version | undefined,
    version?: Version,
    writer?: string,
    members: readonly Asked[] = [],
    read?: Stored,
    roomed: readonly string[] = [],
  ): Promise<Chunks> {
    const held = await Field.open(this.reads, field, kind, { kind: "value", value }, read);
    if (held === undefined) return { kind: "unstarted" };
    const control = held.control;
    const first = held.first;
    const adopted = first !== undefined;
    await held.lay();
    const raw = held.raw;
    const replaced = unseeded(version, control.seeded);
    const fed = version === undefined || adopted || replaced || raw ? -1 : version.counter;
    const folds =
      version === undefined ||
      sameVersion(version, FIRST) ||
      raw ||
      adopted ||
      replaced ||
      sameVersion(version, control.version)
        ? undefined
        : Folds.reached(await this.reads.folds(field, version.counter), version, control.version);
    if (folds !== undefined)
      return {
        kind: "followed",
        ...(await this.#named(
          field,
          held.digest(value),
          control,
          entry,
          writer,
          members,
          roomed,
          fed,
        )),
        folds,
      };
    const collected = control.mapped?.collected;
    const since =
      version === undefined ||
      adopted ||
      replaced ||
      version.counter >= control.version.counter ||
      (collected !== undefined && version.counter < collected)
        ? -1
        : version.counter;
    const chunks: { inc: number; chunk: Uint8Array }[] = [];
    const nested: Nested[] = [];
    const shipped = !raw && !sameVersion(version, control.version);
    const mapped = !shipped || first !== undefined ? [] : await this.reads.maps(field, since);
    const [root, ...parts] = held.parts.map((part) => part.container);
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    for (const [at, container] of [root, ...parts].entries()) {
      const item = container.housed !== undefined;
      const docs: { inc: number; chunk: Uint8Array }[] = item ? [] : chunks;
      if (at > 0) {
        const shelves = container.shelves;
        nested.push({
          address: held.parts[at]?.address ?? [],
          router: container.routed(),
          ...(shelves === undefined ? {} : { directory: shelves }),
          ...(item
            ? {
                docs,
                maps: mapped
                  .filter((doc) => sameAddress(doc.address, container.housed))
                  .map(({ map }) => new Uint8Array(map)),
              }
            : {}),
        });
      }
      if (raw || (sameVersion(version, control.version) && !adopted)) continue;
      for (const each of container.router.entries)
        if (each.version > since)
          docs.push({ inc: each.inc, chunk: await container.document(each.inc, "chunk") });
      if (container.content === "tree" || container.content === "list")
        for (const shelf of container.index.shelves)
          if (shelf.version > since)
            docs.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "ids"),
            });
      if (container.content === "keyed")
        for (const shelf of container.directory.shelves)
          if (shelf.version > since)
            docs.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "slots"),
            });
      if (container.content === "marks")
        for (const shelf of container.valued.shelves)
          if (shelf.version > since)
            docs.push({
              inc: shelf.number,
              chunk: await container.document(shelf.number, "slots"),
            });
    }
    const directory = root.shelves;
    const routed = new Set(
      [root, ...parts]
        .filter((container) => container.housed === undefined)
        .flatMap((container) => container.router.entries.map(({ inc }) => inc)),
    );
    const maps = !shipped
      ? []
      : first !== undefined
        ? first.maps.filter(({ inc }) => !routed.has(inc)).map(({ map }) => map)
        : mapped
            .filter(({ inc, address }) => address === undefined && !routed.has(inc))
            .map(({ map }) => new Uint8Array(map));
    return {
      kind: "started",
      ...(await this.#named(
        field,
        held.digest(value),
        control,
        entry,
        writer,
        members,
        roomed,
        fed,
      )),
      maps,
      ...(held.retired === undefined ? {} : { retired: held.retired }),
      router: Field.router(held.router),
      ...(directory === undefined ? {} : { directory }),
      nested,
      chunks,
      adopted,
      ...(raw ? { raw: value } : {}),
    };
  }

  async #named(
    field: string,
    digest: string,
    control: { readonly version: Version; readonly seed: string; readonly seeded?: Version },
    entry: Version | undefined,
    writer: string | undefined,
    members: readonly Asked[],
    roomed: readonly string[],
    since: number,
  ): Promise<Named> {
    const own = writer === undefined ? undefined : (await this.reads.name(field, writer))?.index;
    const folded = new Map<string, number | undefined>();
    for (const member of roomed) {
      const name = await this.reads.name(field, member);
      if (name?.foldedAt !== undefined && name.foldedAt > since) folded.set(member, name.folded);
    }
    const asked = new Map(members.map(({ writer: member, ready }) => [member, ready]));
    for (const member of folded.keys()) if (!asked.has(member)) asked.set(member, undefined);
    const named: Member[] = [];
    for (const [member, ready] of asked) {
      const index = await this.index(field, member);
      const fed = folded.get(member);
      named.push({
        writer: member,
        status: (await this.status(member, field)) ?? null,
        ...(ready === undefined ? {} : { ready }),
        ...(index === undefined ? {} : { index }),
        ...(fed === undefined ? {} : { folded: fed }),
      });
    }
    const status = writer === undefined ? undefined : ((await this.status(writer, field)) ?? null);
    return {
      control: control.version,
      seed: control.seed,
      ...(control.seeded === undefined ? {} : { seeded: control.seeded }),
      ...(own === undefined ? {} : { own }),
      ...(named.length === 0 ? {} : { members: named }),
      ...(status === undefined ? {} : { status }),
      row: { ...(entry === undefined ? {} : { version: entry }), digest },
    };
  }

  async status(writer: string, field: string): Promise<Status | undefined> {
    const row = await this.reads.status(field, writer);
    if (row === null) return undefined;
    const counter = Records.decode(row.records, row.writer).first;
    return row.through === undefined ? { counter } : { counter, through: row.through };
  }

  async ready(writer: string): Promise<number | undefined> {
    return (await this.admitted(writer))?.ready;
  }

  /** {@link Ahead} */
  async admitted(writer: string): Promise<{ ready: number; clock: number } | undefined> {
    const admission = await this.reads.admission(writer);
    if (admission === null || admission.readyThrough < 0) return undefined;
    return { ready: admission.readyThrough, clock: admission.clock };
  }

  /** {@link Ahead} {@link Sealed} */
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

  /** {@link Sealed} */
  async sealed(writer: string): Promise<boolean> {
    return (await this.reads.admission(writer))?.sealed === true;
  }

  async index(field: string, writer: string): Promise<number | undefined> {
    return (await this.reads.name(field, writer))?.index;
  }

  markers(writer: string): Promise<Doc<"chunkMarkers">[]> {
    return this.reads.markers(writer);
  }
}

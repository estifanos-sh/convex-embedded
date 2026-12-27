/** {@link Reseeded} {@link Covered} */
import type { Doc } from "../server";
import type { Value } from "convex/values";

import type {
  Flipped,
  Raw,
  Repointed,
  Reseeded,
  Covered,
  Digested,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed, Placed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Ahead, Sealed } from "../../../../../docs/spec/sync/reclaim.yaml";
import type { Abreast } from "../../../../../docs/spec/sync/pages.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Floor } from "../../../../../docs/spec/fields/merge.yaml";

import type { Kind } from "../../sequence/schema";
import { type Control, Field, type Stored } from "./field";
import { Dictionary } from "./dictionary";
import { EmbeddedInvariantError } from "../../lib/error";
import type { ConvexReads } from "./reads";
import { sameAddress } from "./store";
import { type Version, sameVersion, unseeded } from "./version";

interface Named {
  readonly control: Version;
  /** {@link Digested} */
  readonly seed: string;
  /** {@link Flipped} */
  readonly seeded?: Version;
  readonly row: { readonly version?: Version; readonly digest: string };
  readonly own?: number;
  /** {@link Ahead} */
  readonly folded?: number;
  /** {@link Indexed} */
  readonly members?: readonly Member[];
}

export type Chunks =
  | { readonly kind: "unstarted" }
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
      readonly floor?: number;
      /** {@link Reseeded} */
      readonly adopted: boolean;
      /** {@link Raw} */
      readonly raw?: Value;
    });

export interface Member {
  readonly writer: string;
  readonly index?: number;
  /** {@link Placed} */
  readonly folded?: number;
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

export class Answers {
  constructor(private readonly reads: ConvexReads) {}

  /** {@link Abreast} */
  static need(this: void, head: Stored): number {
    return head.weight + (head.mapped?.weight ?? 0);
  }

  /** {@link Abreast} */
  async abreast(
    field: string,
    kind: Kind,
    row: { readonly value: Value; readonly digest: string },
    entry: Version | undefined,
    named: { readonly version?: Version; readonly adopted: boolean } | undefined,
    writer: string | undefined,
    roomed: readonly string[],
    read: Stored,
  ): Promise<Chunks> {
    return await this.#chunks(
      field,
      kind,
      row,
      entry,
      named?.version,
      writer,
      read,
      roomed,
      named?.adopted === true,
    );
  }

  /** {@link Repointed}, {@link Reseeded} */
  async chunks(
    field: string,
    kind: Kind,
    value: Value,
    entry: Version | undefined,
    version?: Version,
    writer?: string,
    read?: Stored,
    roomed: readonly string[] = [],
  ): Promise<Chunks> {
    return await this.#chunks(field, kind, { value }, entry, version, writer, read, roomed, false);
  }

  async #chunks(
    field: string,
    kind: Kind,
    { value, digest }: { readonly value: Value; readonly digest?: string },
    entry: Version | undefined,
    named: Version | undefined,
    writer: string | undefined,
    read: Stored | undefined,
    roomed: readonly string[],
    reseed: boolean,
  ): Promise<Chunks> {
    const held = await Field.open(
      this.reads,
      field,
      kind,
      { kind: "value", value, ...(digest === undefined ? {} : { digest }) },
      read,
    );
    if (held === undefined) return { kind: "unstarted" };
    const control = held.control;
    const first = held.first;
    const adopted = first !== undefined;
    await held.lay();
    const raw = held.raw;
    /** {@link Abreast} */
    const version = reseed && !sameVersion(named, control.version) ? undefined : named;
    const replaced = unseeded(version, control.seeded);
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
    const carried = held.answered(shipped && since === -1);
    const [root, ...parts] = carried.map((part) => part.container);
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    for (const [at, container] of [root, ...parts].entries()) {
      const item = container.housed !== undefined;
      const docs: { inc: number; chunk: Uint8Array }[] = item ? [] : chunks;
      if (at > 0) {
        const shelves = container.shelves;
        nested.push({
          address: carried[at]?.address ?? [],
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
      if (raw || (sameVersion(version, control.version) && (!adopted || reseed))) continue;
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
      ...(await this.#named(field, held.digest(value), control, entry, writer, roomed)),
      maps,
      ...(held.retired === undefined ? {} : { retired: held.retired }),
      ...(control.floor === undefined ? {} : { floor: control.floor }),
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
    control: Control,
    entry: Version | undefined,
    writer: string | undefined,
    roomed: readonly string[],
  ): Promise<Named> {
    const dictionary = new Dictionary(this.reads, field, control);
    const name = writer === undefined ? undefined : await dictionary.read(writer);
    const own = name?.index;
    const newest = name?.folded;
    const named: Member[] = [];
    for (const member of new Set(roomed)) {
      const { index, folded } = (await dictionary.read(member)) ?? {};
      if (folded !== undefined)
        named.push({ writer: member, ...(index === undefined ? {} : { index }), folded });
    }
    return {
      control: control.version,
      seed: control.seed,
      ...(control.seeded === undefined ? {} : { seeded: control.seeded }),
      ...(own === undefined ? {} : { own }),
      ...(newest === undefined ? {} : { folded: newest }),
      ...(named.length === 0 ? {} : { members: named }),
      row: { ...(entry === undefined ? {} : { version: entry }), digest },
    };
  }

  async ready(writer: string): Promise<number | undefined> {
    return (await this.admitted(writer))?.ready;
  }

  /** {@link Ahead} */
  async admitted(writer: string): Promise<{ ready: number; clock: number } | undefined> {
    const admission = await this.reads.admission(writer);
    if (admission === null || admission.readyThrough === undefined) return undefined;
    return { ready: admission.readyThrough, clock: admission.clock };
  }

  /** {@link Ahead} {@link Sealed} */
  static standing(
    this: void,
    admission: Doc<"admissions">,
  ): { ready?: number; clock?: number; sealed?: true } {
    return {
      ...(admission.readyThrough === undefined
        ? {}
        : { ready: admission.readyThrough, clock: admission.clock }),
      ...(admission.ended === undefined ? {} : { sealed: true }),
    };
  }

  /** {@link Sealed} */
  async sealed(writer: string): Promise<boolean> {
    return (await this.reads.admission(writer))?.ended !== undefined;
  }

  async dictionary(field: string): Promise<Dictionary> {
    return new Dictionary(this.reads, field, await this.reads.head(field));
  }
}

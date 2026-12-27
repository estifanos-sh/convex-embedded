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
import { type Contained, DOC } from "../engine";
import { type Control, Field, type Stored } from "./field";
import { Dictionary } from "./dictionary";
import { EmbeddedInvariantError } from "../../lib/error";
import type { ConvexReads } from "./reads";
import { housed, sameAddress } from "./store";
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
      { value, ...(digest === undefined ? {} : { digest }) },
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
    const shipped = !raw && !sameVersion(version, control.version);
    const mapped = !shipped || first !== undefined ? [] : await this.reads.maps(field, since);
    const containers = await held.listed(since, shipped && since === -1);
    const [root, ...rest] = containers;
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    const carried = !(raw || (sameVersion(version, control.version) && (!adopted || reseed)));
    const sent = ({ docs }: Contained): { inc: number; chunk: Uint8Array }[] =>
      carried ? docs.map(({ ref, bytes }) => ({ inc: ref.number ?? 0, chunk: bytes })) : [];
    const chunks = sent(root);
    const nested: Nested[] = [];
    for (const container of rest) {
      const item = housed(container.address);
      const docs = sent(container);
      if (item === undefined) chunks.push(...docs);
      const { router, directory } = Answers.#routed(container);
      nested.push({
        address: container.address,
        router,
        ...(directory === undefined ? {} : { directory }),
        ...(item === undefined
          ? {}
          : {
              docs,
              maps: mapped
                .filter((doc) => sameAddress(doc.address, item))
                .map(({ map }) => new Uint8Array(map)),
            }),
      });
    }
    const routed = new Set(
      containers
        .filter(({ address }) => housed(address) === undefined)
        .flatMap((container) => container.routed),
    );
    const maps = !shipped
      ? []
      : first !== undefined
        ? first.docs
            .filter(({ ref }) => ref.tag === DOC.map && !routed.has(ref.number ?? 0))
            .map(({ bytes }) => bytes)
        : mapped
            .filter(({ inc, address }) => address === undefined && !routed.has(inc))
            .map(({ map }) => new Uint8Array(map));
    const retired = root.routed.reduce<number | undefined>(
      (at, inc) => (at === undefined || inc < at ? inc : at),
      control.mapped?.least,
    );
    return {
      kind: "started",
      ...(await this.#named(field, held.digest(value), control, entry, writer, roomed)),
      maps,
      ...(retired === undefined ? {} : { retired }),
      ...(control.floor === undefined ? {} : { floor: control.floor }),
      ...Answers.#routed(root),
      nested,
      chunks,
      adopted,
      ...(raw ? { raw: value } : {}),
    };
  }

  static #routed({ state }: Contained): { router: Uint8Array; directory?: Uint8Array } {
    const router = state.find(({ ref }) => ref.tag === DOC.router)?.bytes;
    if (router === undefined)
      throw new EmbeddedInvariantError("chunked: a container with no router");
    const directory = state.find(({ ref }) => ref.tag === DOC.shelves)?.bytes;
    return { router, ...(directory === undefined ? {} : { directory }) };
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

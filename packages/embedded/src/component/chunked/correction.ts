/** {@link Diff} {@link Born} */
import type { Value } from "convex/values";

import { Writer as Bytes } from "../../lib/writer";
import type { Author } from "../../sequence/chunk/author";
import { type Chunk, writeSpans } from "../../sequence/chunk/codec";
import { type Address, type Edited, Fold, type View, type Views } from "../../sequence/chunk/fold";
import { ItemId } from "../../sequence/chunk/items";
import { indexed } from "../../sequence/chunk/names";
import { Row } from "../../sequence/chunk/op";
import type { Tie } from "../../sequence/chunk/tie";
import type { Vertex } from "../../sequence/chunk/tree";
import { type Kind, emptyValue } from "../../sequence/schema";
import { equalValues, valueField } from "../../sequence/values";
import { Engine, type Window, writeKind } from "../engine";
import type { Born } from "../../../../../docs/spec/fields/merge.yaml";
import type { Composed, Diff } from "../../../../../docs/spec/fields/kinds.yaml";

/** {@link Diff} */
export type Take =
  | { readonly kind: "whole"; readonly view: View }
  | { readonly kind: "items"; readonly view: View; readonly from: number; readonly to: number }
  | {
      readonly kind: "written";
      readonly view: View;
      readonly written: Value;
      readonly cut?: readonly Window[] | undefined;
    }
  | {
      readonly kind: "stood";
      readonly nodes: readonly Vertex[];
      readonly chunks: readonly Chunk[];
    };

export interface Sought {
  readonly address: Address;
  readonly written: Value;
  readonly base: Pick<View, "router" | "maps">;
  readonly takes: readonly Take[];
}

/** {@link Composed} */
export type Lent =
  | { readonly kind: "view"; readonly address: Address; readonly view: View }
  | { readonly kind: "unmoved"; readonly address: Address };

const TAGS = { whole: 0, items: 1, written: 2, stood: 3 } as const satisfies Record<
  Take["kind"],
  number
>;

const writeAddress = (out: Bytes, address: Address): void => {
  out.count(address.length);
  for (const segment of address) out.str(segment);
};

const writeNumbered = <T extends { encode(): Uint8Array }>(
  out: Bytes,
  documents: readonly T[],
  number: (document: T) => number,
): void => {
  out.count(documents.length);
  for (const document of documents) {
    out.u32(number(document));
    out.bytes(document.encode());
  }
};

export const writeMaps = (out: Bytes, maps: View["maps"] | undefined): void => {
  const all = maps?.all ?? [];
  out.count(all.length);
  for (const map of all) out.bytes(Bytes.encode((inner) => map.write(inner)));
};

const writeBase = (out: Bytes, view: Pick<View, "router" | "maps">): void => {
  out.bytes(Bytes.encode((inner) => view.router.write(inner)));
  writeMaps(out, view.maps);
};

const writeDocuments = (out: Bytes, view: View): void => {
  writeNumbered(out, view.chunks, (chunk) => chunk.inc);
  writeNumbered(out, view.ids, (ids) => ids.number);
  writeNumbered(out, view.slots, (slots) => slots.number);
  writeNumbered(out, view.values, (values) => values.number);
};

const writeTake = (out: Bytes, take: Take): void => {
  out.byte(TAGS[take.kind]);
  if (take.kind === "stood") {
    writeNumbered(out, take.chunks, (chunk) => chunk.inc);
    writeSpans(
      out,
      take.nodes.map((node) => node.key),
      indexed(),
    );
    for (const node of take.nodes) {
      out.str(node.item.id.text);
      out.value(node.item.value);
      out.bool(node.parent !== undefined);
      if (node.parent !== undefined) out.str(node.parent.text);
    }
    return;
  }
  writeDocuments(out, take.view);
  if (take.kind === "items") {
    out.u32(take.from);
    out.u32(take.to);
    return;
  }
  if (take.kind !== "written") return;
  out.value(take.written);
  out.bool(take.cut !== undefined);
  if (take.cut === undefined) return;
  out.count(take.cut.length);
  for (const window of take.cut)
    for (const at of [window.from, window.to, window.at, window.len]) out.u32(at);
};

/** {@link Diff} {@link Born} */
export class Correction {
  constructor(
    private readonly kind: Kind,
    private readonly author: Author,
    private readonly tie: Tie,
    /** {@link Born} */
    private readonly born = false,
    /** {@link Composed} */
    private readonly floor = 0,
  ) {}

  /** {@link Born} {@link Composed} */
  written(views: Views, written: Value, counter: { next: number }): Edited[] {
    const sought: Sought[] = [];
    const lent: Lent[] = [];
    const fold = new Fold(this.kind);
    for (const address of fold.addresses) {
      const kind = fold.at(address);
      const now =
        address.length === 0
          ? written
          : (Fold.reached(written, address) ?? emptyValue(kind) ?? null);
      const view = views.view(address);
      sought.push({ address, written: now, base: view, takes: [{ kind: "whole", view }] });
      lent.push(...this.lent(views, kind, address, now));
    }
    return this.edits(sought, lent, counter, true);
  }

  /** {@link Composed} */
  lent(views: Views, kind: Kind, address: Address, written: Value, shown?: Value): Lent[] {
    if ((kind.kind !== "list" && kind.kind !== "tree") || !Array.isArray(written)) return [];
    const contained = new Fold(kind.item).contained;
    if (contained.length === 0) return [];
    const held = new Map(
      Array.isArray(shown) ? shown.map((each) => [valueField(each, "_id"), each]) : [],
    );
    return written.flatMap((each): Lent[] => {
      const name = valueField(each, "_id");
      const id = typeof name === "string" ? ItemId.decode(name) : undefined;
      if (id === undefined) return [];
      const item = [...address, Fold.segment(id)];
      const was = held.get(name);
      if (was !== undefined && equalValues(was, each)) return [{ kind: "unmoved", address: item }];
      return contained.flatMap((path): Lent[] => {
        const at = [...item, ...path];
        const inner = new Fold(kind.item).at(path);
        return [
          { kind: "view", address: at, view: views.view(at) },
          ...this.lent(
            views,
            inner,
            at,
            Fold.reached(each, path) ?? null,
            was === undefined ? undefined : Fold.reached(was, path),
          ),
        ];
      });
    });
  }

  /** {@link Diff} */
  edits(
    sought: readonly Sought[],
    lent: readonly Lent[],
    counter: { next: number },
    nested: boolean,
  ): Edited[] {
    const reader = Engine.correct((out) => {
      writeKind(out, this.kind);
      out.bool(this.born);
      out.bool(nested);
      out.bool(this.author.minter === "deployment");
      const who = this.author.who;
      out.bool(typeof who !== "number");
      out.u32(typeof who === "number" ? who : who.named);
      out.u64((BigInt(this.tie.hi) << 32n) | BigInt(this.tie.lo));
      out.u64(BigInt(counter.next));
      out.u32(this.floor);
      out.count(sought.length);
      for (const each of sought) {
        writeAddress(out, each.address);
        out.value(each.written);
        out.count(each.takes.length);
        if (each.takes.length > 0) writeBase(out, each.base);
        for (const take of each.takes) writeTake(out, take);
      }
      out.count(lent.length);
      for (const each of lent) {
        writeAddress(out, each.address);
        out.bool(each.kind === "view");
        if (each.kind !== "view") continue;
        writeBase(out, each.view);
        writeDocuments(out, each.view);
      }
    });
    counter.next = Number(reader.u64());
    return Array.from({ length: reader.count() }, () => {
      const address = Array.from({ length: reader.count() }, () => reader.str());
      return { address, ops: [...Row.decode(reader.bytes(), Row.OWN, this.tie).ops] };
    });
  }
}

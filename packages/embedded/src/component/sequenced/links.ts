import { jsonToConvex } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Spliced } from "../../sequence/v2/field";
import { FOLD } from "../../sequence/v2/integrate";
import type { Key } from "../../sequence/v2/store";
import type { Based, Linked, LinkedRead, Read } from "./answers";
import { Bytes } from "./bytes";
import { Framed } from "./framed";
import { Rope, type Splice } from "./rope";
import { Scanned } from "./scanned";
import type { Chained } from "../../../../../docs/spec/fields/base.yaml";

interface Chain {
  readonly pages: Map<string, readonly [Key, Uint8Array]>;
  json: string;
  at: number;
}

/** A push's read-ahead rebuilt whole, link by link ({@link Chained}). */
export class Links {
  readonly #chains = new Map<string, Chain>();

  /** `read`, the next record's, each `B` whole. */
  async whole(read: LinkedRead): Promise<Read> {
    const order = read
      .flatMap((row) => row.fields)
      .sort((a, b) => (a.base.chain?.at ?? 0) - (b.base.chain?.at ?? 0));
    const rebuilt = new Map<(typeof order)[number], Based>();
    for (const field of order) rebuilt.set(field, await this.#base(field.ref, field.base));
    return read.map((row) => ({
      ...row,
      fields: row.fields.map((field) => ({ ...field, base: rebuilt.get(field) ?? field.base })),
    }));
  }

  async #base(ref: string, linked: Linked): Promise<Based> {
    const { chain, state, ...based } = linked;
    if (chain === undefined) return state === undefined ? based : { ...based, state };
    if (state === undefined) throw new EmbeddedInvariantError("sequencer: a link with no frame");
    let held = this.#chains.get(ref);
    if (chain.json !== undefined) {
      held = { pages: new Map(), json: chain.json, at: chain.at };
      this.#chains.set(ref, held);
    } else if (held === undefined || chain.edits === undefined || chain.at !== held.at + 1)
      throw new EmbeddedInvariantError("sequencer: a link out of its chain");
    else {
      held.json = await Links.#apply(held.json, chain.edits);
      held.at = chain.at;
    }
    const link = Framed.decode(Bytes.of(state));
    for (const entry of link.pages) held.pages.set(entry[0].key, entry);
    const pages = [...held.pages.values()].filter(([key]) => chain.whole || key.version >= FOLD);
    const frame = new Framed(link.version, link.tops, link.lists, pages).encode();
    return { ...based, state: Bytes.buffer(frame), value: jsonToConvex(JSON.parse(held.json)) };
  }

  /** `json` with `edits` applied as `Rope.render` applies them. */
  static async #apply(this: void, json: string, edits: readonly Spliced[]): Promise<string> {
    const members = new Scanned(json);
    const splices: (Splice & { readonly index: number })[] = [];
    for (const [index, edit] of edits.entries())
      splices.push({ ...(await Rope.splice(edit, members)), index });
    splices.sort((a, b) => a.at - b.at || a.index - b.index);
    const parts: string[] = [];
    let from = 0;
    for (const { at, del, text } of splices) {
      parts.push(json.slice(from, at), text);
      from = at + del;
    }
    parts.push(json.slice(from));
    return parts.join("");
  }
}

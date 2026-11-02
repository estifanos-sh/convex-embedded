import { jsonToConvex, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { pointerPart } from "../../schema/id";
import type { Spliced } from "../../sequence/v2/field";
import type { Key } from "../../sequence/v2/store";
import { Values } from "../../sequence/values";
import type { Based, Linked, LinkedRead, Read } from "./answers";
import { Bytes } from "./bytes";
import { Framed } from "./framed";
import { Rope, type Splice } from "./rope";
import { Scanned } from "./scanned";
import type { Chained } from "../../../../../docs/spec/fields/base.yaml";
import type { Shared } from "../../../../../docs/spec/fields/lineage.yaml";

/** Each id in each of `values` the run's handler reads as another, by its pointer from `field`. */
export type Hosting = (
  table: string,
  field: string,
  values: readonly Value[],
) => Promise<readonly (readonly { readonly path: string; readonly id: string }[])[]>;

const QUOTE = 0x22;
const BACKSLASH = 0x5c;
const COMMA = 0x2c;
const COLON = 0x3a;
const OPEN_ARRAY = 0x5b;
const CLOSE_ARRAY = 0x5d;
const OPEN_OBJECT = 0x7b;
const CLOSE_OBJECT = 0x7d;

interface Chain {
  readonly pages: Map<string, readonly [Key, Uint8Array]>;
  json: string;
  at: number;
}

type Step = string | number;

interface Placed {
  readonly edit: Spliced;
  readonly stub: Value;
  readonly pointers: readonly string[];
  readonly keyed: boolean;
}

/** A push's read-ahead rebuilt whole, link by link ({@link Chained}). */
export class Links {
  readonly #chains = new Map<string, Chain>();

  constructor(private readonly hosting: Hosting) {}

  /** `read`, the next record's, each `B` whole ({@link Shared}). */
  async whole(read: LinkedRead): Promise<Read> {
    const order = read
      .flatMap(({ table, fields }) => fields.map((field) => ({ table, field })))
      .sort((a, b) => (a.field.base.chain?.at ?? 0) - (b.field.base.chain?.at ?? 0));
    const rebuilt = new Map<(typeof order)[number]["field"], Based>();
    for (const { table, field } of order) rebuilt.set(field, await this.#base(table, field));
    return read.map((row) => ({
      ...row,
      fields: row.fields.map((field) => ({ ...field, base: rebuilt.get(field) ?? field.base })),
    }));
  }

  async #base(
    table: string,
    { field, ref, base: linked }: { field: string; ref: string; base: Linked },
  ): Promise<Based> {
    const { chain, state, ...based } = linked;
    if (chain === undefined) return state === undefined ? based : { ...based, state };
    if (state === undefined) throw new EmbeddedInvariantError("sequencer: a link with no frame");
    let held = this.#chains.get(ref);
    if (chain.json !== undefined) {
      held = { pages: new Map(), json: await this.#json(table, field, chain.json), at: chain.at };
      this.#chains.set(ref, held);
    } else if (held === undefined || chain.edits === undefined || chain.at !== held.at + 1)
      throw new EmbeddedInvariantError("sequencer: a link out of its chain");
    else {
      held.json = await this.#apply(table, field, held.json, chain.edits);
      held.at = chain.at;
    }
    const link = Framed.decode(Bytes.of(state));
    for (const entry of link.pages) held.pages.set(entry[0].key, entry);
    const frame = new Framed(link.version, link.tops, link.lists, [
      ...held.pages.values(),
    ]).encode();
    return { ...based, state: Bytes.buffer(frame), json: held.json };
  }

  async #json(table: string, field: string, json: string): Promise<string> {
    const [ids = []] = await this.hosting(table, field, [jsonToConvex(JSON.parse(json))]);
    return Links.#replace(json, `/${pointerPart(field)}`, ids);
  }

  /** `json` with `edits` applied as `Rope.render` applies them, their ids hosted in one lookup. */
  async #apply(
    table: string,
    field: string,
    json: string,
    edits: readonly Spliced[],
  ): Promise<string> {
    const members = new Scanned(json);
    const placed: Placed[] = [];
    for (const edit of edits) placed.push(await Links.#placed(field, members, edit));
    const hosted = await this.hosting(
      table,
      field,
      placed.map(({ stub }) => stub),
    );
    const splices: (Splice & { readonly index: number })[] = [];
    for (const [index, place] of placed.entries())
      splices.push({
        ...(await Rope.splice(Links.#hosted(place, hosted[index] ?? []), members)),
        index,
      });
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

  /** `edit`'s members nested at their container's keys, so the schema walk reaches them. */
  static async #placed(field: string, members: Scanned, edit: Spliced): Promise<Placed> {
    const parse = (text: string): Value => jsonToConvex(JSON.parse(text));
    if ("value" in edit && edit.path.length === 0)
      return {
        edit,
        stub: parse(edit.value),
        pointers: [`/${pointerPart(field)}`],
        keyed: false,
      };
    const container = "value" in edit ? edit.path.slice(0, -1) : edit.path;
    const steps: Step[] = [];
    let at = 0;
    for (const [depth, index] of container.entries()) {
      steps.push((await members.key(at, depth + 1, index)) ?? index);
      at = await members.valued(at, depth + 1, index);
    }
    const level = container.length + 1;
    let placed: Value;
    let keys: readonly (string | undefined)[];
    if ("value" in edit) {
      const key = await members.key(at, level, edit.path[container.length] ?? 0);
      keys = [key];
      placed = key === undefined ? [parse(edit.value)] : { [key]: parse(edit.value) };
    } else if (members.keyed(at)) {
      const entries = edit.members.map(
        (text) => Object.entries(Values.object(parse(`{${text}}`)) ?? {})[0],
      );
      keys = entries.map((entry) => entry?.[0]);
      placed = Object.fromEntries(entries.flatMap((entry) => (entry === undefined ? [] : [entry])));
    } else {
      keys = edit.members.map(() => undefined);
      placed = edit.members.map(parse);
    }
    let stub = placed;
    for (const step of [...steps].reverse())
      stub = typeof step === "number" ? [stub] : { [step]: stub };
    const base = [field, ...steps]
      .map((step) => (typeof step === "number" ? "/0" : `/${pointerPart(step)}`))
      .join("");
    return {
      edit,
      stub,
      pointers: keys.map((key, index) => `${base}/${key === undefined ? index : pointerPart(key)}`),
      keyed: !("value" in edit) && keys.some((key) => key !== undefined),
    };
  }

  static #hosted(
    this: void,
    { edit, pointers, keyed }: Placed,
    ids: readonly { readonly path: string; readonly id: string }[],
  ): Spliced {
    if (ids.length === 0) return edit;
    if ("value" in edit)
      return { ...edit, value: Links.#replace(edit.value, pointers[0] ?? "", ids) };
    return {
      ...edit,
      members: edit.members.map((text, index) => {
        const pointer = pointers[index] ?? "";
        if (!keyed) return Links.#replace(text, pointer, ids);
        const colon = Links.#colon(text);
        return text.slice(0, colon) + Links.#replace(text.slice(colon), pointer, ids);
      }),
    };
  }

  static #colon(member: string): number {
    for (let at = 1; at < member.length; at++) {
      const char = member.charCodeAt(at);
      if (char === BACKSLASH) at++;
      else if (char === QUOTE) return member.indexOf(":", at) + 1;
    }
    throw new EmbeddedInvariantError("sequencer: a member with no key");
  }

  /**
   * `json`, a value's text at pointer `root`, with each string at a pointer `ids` names replaced by
   * its id in place: the text is never serialized again, so its members keep their order.
   */
  static #replace(
    json: string,
    root: string,
    ids: readonly { readonly path: string; readonly id: string }[],
  ): string {
    if (ids.length === 0) return json;
    const named = new Map(ids.map(({ path, id }) => [path, id]));
    const open: { keyed: boolean; index: number; key: string; naming: boolean }[] = [];
    const parts: string[] = [];
    let from = 0;
    for (let at = 0; at < json.length && named.size > 0; at++) {
      const char = json.charCodeAt(at);
      const top = open.at(-1);
      if (char === QUOTE) {
        let end = at + 1;
        let escaped = false;
        for (; end < json.length; end++) {
          const next = json.charCodeAt(end);
          if (next === BACKSLASH) {
            escaped = true;
            end++;
          } else if (next === QUOTE) break;
        }
        const text = (): string => {
          const raw = json.slice(at + 1, end);
          return escaped ? String(JSON.parse(json.slice(at, end + 1))) : raw;
        };
        if (top?.naming === true) top.key = text();
        else {
          const path =
            root +
            open.map((level) => `/${level.keyed ? pointerPart(level.key) : level.index}`).join("");
          const id = named.get(path);
          if (id !== undefined) {
            named.delete(path);
            parts.push(json.slice(from, at), JSON.stringify(id));
            from = end + 1;
          }
        }
        at = end;
      } else if (char === OPEN_OBJECT || char === OPEN_ARRAY)
        open.push({ keyed: char === OPEN_OBJECT, index: 0, key: "", naming: char === OPEN_OBJECT });
      else if (char === CLOSE_OBJECT || char === CLOSE_ARRAY) open.pop();
      else if (char === COLON && top !== undefined) top.naming = false;
      else if (char === COMMA && top !== undefined) {
        top.index++;
        top.naming = top.keyed;
      }
    }
    parts.push(json.slice(from));
    return parts.join("");
  }
}

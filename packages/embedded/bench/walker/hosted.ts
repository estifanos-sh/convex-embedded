/**
 * {@link Hosted}, {@link Runs}: the runs, writers and bytes a text's pages hold after `n` and `10n`
 * hosted writes, each typing one character at its end and settled, and the runs of the page the
 * last one landed on (the page a hosted fold reads and rewrites), the component's own handlers
 * (`fields.hosted`, `fields.compile`, `fields.fold`) run over the in-memory store; and
 * {@link Located}: the documents and bytes `fields.compile` reads for one hosted character typed
 * at the end and at a drawn position of a text of `n` and `10n` characters, pasted in drawn places;
 * and {@link Adopted}: what it reads adopting one character a plain write moved in that text; and
 * {@link Unhosted}: what rendering the ids of a field titled by such a text reads.
 */
import type { Value } from "convex/values";

import { Domain } from "../../src/lib/domain";
import { EmbeddedInvariantError } from "../../src/lib/error";
import { hashValue } from "../../src/lib/hash";
import type { Kind } from "../../src/sequence/schema";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import { compile, fold, hosted } from "../../src/component/fields";
import { Field } from "../../src/component/sequenced/field";
import { Render } from "../../src/component/sequenced/render";
import { Spent } from "./located";
import { Store } from "./store";
import type { Adopted, Hosted, Located, Runs } from "../../../../docs/spec/fields/log.yaml";
import type { Unhosted } from "../../../../docs/spec/fields/lineage.yaml";

interface Stored {
  readonly writer: number;
  readonly clock: number;
  readonly len: number;
  readonly text: string;
}

interface Page {
  readonly writers: readonly string[];
  readonly runs: readonly Stored[];
}

const decodeStored = (run: unknown): Stored | undefined => {
  if (!Array.isArray(run)) return undefined;
  const held: unknown[] = run;
  const [writer, clock, len, , , , , , text] = held;
  return typeof writer === "number" &&
    typeof clock === "number" &&
    typeof len === "number" &&
    typeof text === "string"
    ? { writer, clock, len, text }
    : undefined;
};

const decodePage = (body: string): Page | undefined => {
  const parsed: unknown = JSON.parse(body);
  if (typeof parsed !== "object" || parsed === null) return undefined;
  const w: unknown = Reflect.get(parsed, "w");
  const r: unknown = Reflect.get(parsed, "r");
  if (!Array.isArray(w) || !Array.isArray(r)) return undefined;
  const held: unknown[] = w;
  const stored: unknown[] = r;
  const writers = held.flatMap((hex) => (typeof hex === "string" ? [hex] : []));
  const runs = stored.flatMap((run) => {
    const decoded = decodeStored(run);
    return decoded === undefined ? [] : [decoded];
  });
  return writers.length === held.length && runs.length === stored.length
    ? { writers, runs }
    : undefined;
};

interface Counts {
  shared: number;
  runs: number;
  landing: number;
  writers: number;
  pages: number;
  ids: number;
  bytes: number;
}

const KIND: Kind = { kind: "text" };

interface Shape {
  readonly kind: Kind;
  readonly value: (text: string) => Value;
}

const TEXT: Shape = { kind: KIND, value: (text) => text };
const TITLED: Shape = {
  kind: { kind: "map", fields: [["title", KIND]] },
  value: (title) => ({ title }),
};
const OWNER = { table: "rows", rowId: "rows:1", name: "f" };

interface Compiled {
  readonly pages: number;
  readonly end: Spent;
  readonly drawn: Spent;
}

const PASTE = 8;
const FIELD = "compiled text";

interface Pasted {
  readonly store: Store;
  readonly text: string;
  readonly draw: (below: number) => number;
}

interface Adoption {
  readonly adoption: Spent;
  readonly rendered: Spent;
}

export class HostedCost {
  static async #write(
    store: Store,
    field: string,
    text: string,
    typed: string,
    { kind, value }: Shape = TEXT,
  ): Promise<Spent> {
    const written = value(typed);
    const digest = hashValue(Domain.PLAIN, written);
    const head =
      text === "" ? {} : { head: value(text), headDigest: hashValue(Domain.PLAIN, value(text)) };
    const spent = new Spent();
    await store.run(async (ctx) => {
      const runQuery = async (_ref: unknown, args: unknown): Promise<unknown> =>
        await spent.count(store, async () =>
          Reflect.apply(Reflect.get(compile, "_handler"), compile, [ctx, args]),
        );
      return await Reflect.apply(Reflect.get(hosted, "_handler"), hosted, [
        { ...ctx, runQuery },
        { writes: [{ field, owner: OWNER, kind, ...head, written, digest }], bump: [] },
      ]);
    });
    for (let more = true; more;) {
      const folded: { readonly more: boolean } = await store.run(async (ctx) =>
        Reflect.apply(Reflect.get(fold, "_handler"), fold, [
          ctx,
          {
            table: OWNER.table,
            rowId: OWNER.rowId,
            fields: [{ name: OWNER.name, kind, seen: digest, held: { heads: [] } }],
          },
        ]),
      );
      more = folded.more;
    }
    return spent;
  }

  static async #pasted(n: number, shape: Shape = TEXT): Promise<Pasted> {
    const store = new Store();
    await store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "0".repeat(32),
        first: true,
      });
    });
    let seed = 0x9e3779b9;
    const draw = (below: number): number => {
      seed ^= seed << 13;
      seed ^= seed >>> 17;
      seed ^= seed << 5;
      return (seed >>> 0) % (below + 1);
    };
    let text = "";
    for (let at = 0; at < n / PASTE; at++) {
      const place = draw(text.length);
      const pasted = String.fromCharCode(97 + (at % 26)).repeat(PASTE);
      const written = text.slice(0, place) + pasted + text.slice(place);
      await HostedCost.#write(store, FIELD, text, written, shape);
      text = written;
    }
    return { store, text, draw };
  }

  /** {@link Unhosted}: what rendering a titled field's ids reads, beside its whole value. */
  static async titled(n: number): Promise<{ ids: Spent; whole: Spent }> {
    const { store, text } = await HostedCost.#pasted(n, TITLED);
    const [ids, whole] = [new Spent(), new Spent()];
    const [held, rendered] = await store.run(async ({ db }, snapshot) => {
      const field = HostedCost.#field(
        await Reflect.apply(Field.open, Field, [db, FIELD, TITLED.kind, snapshot]),
      );
      return [
        await ids.count(store, async () => await Render.ids(field)),
        await whole.count(store, async () => await Render.value(field)),
      ];
    });
    if (JSON.stringify(rendered) !== JSON.stringify(TITLED.value(text)) || held === undefined)
      throw new EmbeddedInvariantError("hosted: a titled field renders other than it was written");
    return { ids, whole };
  }

  /** {@link Adopted}: a hosted run over a row a plain write moved one character in. */
  static async adopted(n: number): Promise<Adoption> {
    const { store, text, draw } = await HostedCost.#pasted(n);
    const place = draw(text.length - 1);
    const plain = `${text.slice(0, place)}y${text.slice(place + 1)}`;
    const adoption = await HostedCost.#write(store, FIELD, plain, plain);
    const rendered = new Spent();
    const shown = await store.run(async ({ db }, snapshot) => {
      const field = HostedCost.#field(
        await Reflect.apply(Field.open, Field, [db, FIELD, KIND, snapshot]),
      );
      return await rendered.count(store, async () => await Render.value(field));
    });
    if (shown !== plain)
      throw new EmbeddedInvariantError("hosted: an adoption renders other than the row holds");
    return { adoption, rendered };
  }

  static #field(this: void, opened: unknown): Field {
    if (opened instanceof Field) return opened;
    throw new EmbeddedInvariantError("hosted: Field.open answered no field");
  }

  /** {@link Located} */
  static async compiled(n: number): Promise<Compiled> {
    const { store, draw, text: typed } = await HostedCost.#pasted(n);
    const field = FIELD;
    let text = typed;
    const end = await HostedCost.#write(store, field, text, `${text}z`);
    text = `${text}z`;
    const place = draw(text.length);
    const drawn = await HostedCost.#write(
      store,
      field,
      text,
      `${text.slice(0, place)}y${text.slice(place)}`,
    );
    const pages = [...store.table("fieldPages").values()].filter((doc) => doc.field === field);
    const shown = HostedCost.#text(store, field);
    if (shown !== text.slice(0, place) + "y" + text.slice(place))
      throw new EmbeddedInvariantError(`hosted: the pages hold ${shown.length} scalars not typed`);
    return { pages: pages.length, end, drawn };
  }

  static #text(store: Store, field: string): string {
    const root = [...store.table("fieldRoots").values()].find((doc) => doc.field === field);
    const containers: unknown = root?.containers;
    if (!Array.isArray(containers)) throw new EmbeddedInvariantError("hosted: no root");
    const read = (entries: unknown, level: number): string =>
      (Array.isArray(entries) ? entries : [])
        .map((entry: unknown) => {
          const id: unknown = Reflect.get(Object(entry), "id");
          const doc = store
            .table(level === 1 ? "fieldPages" : "fieldNodes")
            .get(typeof id === "string" ? id : "");
          if (level > 1) return read(doc?.entries, level - 1);
          const page = typeof doc?.body === "string" ? decodePage(doc.body) : undefined;
          return (page?.runs ?? []).map(({ text }) => text).join("");
        })
        .join("");
    return containers
      .map((container: unknown) =>
        read(
          Reflect.get(Object(container), "entries"),
          Number(Reflect.get(Object(container), "depth")),
        ),
      )
      .join("");
  }

  static async run(n: number): Promise<Counts> {
    const store = new Store();
    await store.run(async ({ db }) => {
      await db.insert("contracts", {
        wire: CURRENT_WIRE_CONTRACT_ID,
        resetting: false,
        epoch: "0".repeat(32),
        first: true,
      });
    });
    const field = "hosted text";
    let text = "";
    for (let at = 0; at < n; at++) {
      const written = text + (at % 2 === 0 ? "a" : "b");
      const digest = hashValue(Domain.PLAIN, written);
      const head = at === 0 ? {} : { head: text, headDigest: hashValue(Domain.PLAIN, text) };
      await store.run(async (ctx) => {
        const runQuery = async (_ref: unknown, args: unknown) =>
          await Reflect.apply(Reflect.get(compile, "_handler"), compile, [ctx, args]);
        return await Reflect.apply(Reflect.get(hosted, "_handler"), hosted, [
          { ...ctx, runQuery },
          { writes: [{ field, owner: OWNER, kind: KIND, ...head, written, digest }], bump: [] },
        ]);
      });
      text = written;
      for (let more = true; more;) {
        const folded: { readonly more: boolean } = await store.run(async (ctx) =>
          Reflect.apply(Reflect.get(fold, "_handler"), fold, [
            ctx,
            {
              table: OWNER.table,
              rowId: OWNER.rowId,
              fields: [{ name: OWNER.name, kind: KIND, seen: digest, held: { heads: [] } }],
            },
          ]),
        );
        more = folded.more;
      }
    }
    const pages = [...store.table("fieldPages").values()].filter((doc) => doc.field === field);
    const counts: Counts = {
      shared: 0,
      runs: 0,
      landing: 0,
      writers: 0,
      pages: pages.length,
      ids: 0,
      bytes: 0,
    };
    const landing = pages.reduce<(typeof pages)[number] | undefined>(
      (last, page) => (last === undefined || page._creationTime > last._creationTime ? page : last),
      undefined,
    );
    let shown = "";
    const minted = new Set<string>();
    for (const { body } of pages) {
      const page = typeof body === "string" ? decodePage(body) : undefined;
      if (typeof body !== "string" || page === undefined)
        throw new EmbeddedInvariantError("hosted: a page holds no runs");
      counts.runs += page.runs.length;
      if (body === landing?.body) counts.landing = page.runs.length;
      counts.writers += page.writers.length;
      counts.bytes += body.length;
      for (const { writer, clock, len, text } of page.runs) {
        shown += text;
        const hex = page.writers[writer] ?? "";
        for (let at = clock; at < clock + len; at++) {
          const id = `${hex}:${at}`;
          if (minted.has(id)) counts.shared += 1;
          minted.add(id);
        }
      }
    }
    if (shown.length !== text.length)
      throw new EmbeddedInvariantError(`hosted: the pages hold ${shown.length} of ${n} scalars`);
    counts.ids = [...store.table("fieldIds").values()].filter((doc) => doc.field === field).length;
    return counts;
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 100;
    const [small, large] = [await HostedCost.run(n), await HostedCost.run(10 * n)];
    const lines: string[] = [];
    let flat = true;
    for (const [name, unit, at, atM] of [
      ["runs", "runs its text pages hold", small.runs, large.runs],
      ["landing", "runs the page its last write landed on holds", small.landing, large.landing],
      ["writers", "writers its text pages list", small.writers, large.writers],
      ["ids", "fieldIds rows filed for it", small.ids, large.ids],
      ["overhead", "page bytes past its characters", small.bytes - n, large.bytes - 10 * n],
    ] as const) {
      const pass = atM <= 2 * Math.max(at, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "R2", gate: `hosted typed ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: "<= 2x", pass })}`,
      );
    }
    const unique = small.shared === 0 && large.shared === 0;
    flat &&= unique;
    lines.push(
      `gate ${JSON.stringify({ item: "R2", gate: "hosted typed shared ids (TS)", unit: "scalars whose id another scalar holds", n, m: 10 * n, at: small.shared, atM: large.shared, bound: "= 0", pass: unique })}`,
    );
    lines.push(
      `note ${JSON.stringify({ item: "R2", pages: [small.pages, large.pages], bytesPerCharacter: [small.bytes / n, large.bytes / (10 * n)], runsPerPage: [small.runs / small.pages, large.runs / large.pages] })}`,
    );
    const chars = 4_096;
    const [few, many] = [await HostedCost.compiled(chars), await HostedCost.compiled(10 * chars)];
    for (const [name, at, atM] of [
      ["end documents", few.end.documents, many.end.documents],
      ["drawn documents", few.drawn.documents, many.drawn.documents],
      ["drawn bytes", few.drawn.bytes, many.drawn.bytes],
      ["end parses", few.end.parses, many.end.parses],
      ["end units", few.end.units, many.end.units],
      ["drawn parses", few.drawn.parses, many.drawn.parses],
      ["drawn units", few.drawn.units, many.drawn.units],
    ] as const) {
      const pass = atM <= 2 * Math.max(at, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "R2", gate: `hosted compile ${name} (TS)`, unit: "what fields.compile reads for one typed character", n: chars, m: 10 * chars, at, atM, bound: "<= 2x", pass })}`,
      );
    }
    const [light, heavy] = [await HostedCost.adopted(chars), await HostedCost.adopted(10 * chars)];
    lines.push(
      `note ${JSON.stringify({ item: "R2", adoption: "what fields.compile reads adopting one character a plain write moved, whole until the tree carries what each entry renders", n: chars, m: 10 * chars, documents: [light.adoption.documents, heavy.adoption.documents], bytes: [light.adoption.bytes, heavy.adoption.bytes], parses: [light.adoption.parses, heavy.adoption.parses] })}`,
    );
    const [short, long] = [await HostedCost.titled(chars), await HostedCost.titled(10 * chars)];
    for (const [name, at, atM] of [
      ["documents", short.ids.documents, long.ids.documents],
      ["bytes", short.ids.bytes, long.ids.bytes],
    ] as const) {
      const pass = atM <= 2 * Math.max(at, 1);
      flat &&= pass;
      lines.push(
        `gate ${JSON.stringify({ item: "R2", gate: `hosted ids render ${name} (TS)`, unit: "what rendering a titled field's ids reads", n: chars, m: 10 * chars, at, atM, bound: "<= 2x", pass })}`,
      );
    }
    lines.push(
      `note ${JSON.stringify({ item: "R2", titledWhole: [short.whole, long.whole].map(({ documents, bytes, parses }) => ({ documents, bytes, parses })) })}`,
    );
    lines.push(
      `note ${JSON.stringify({ item: "R2", adoptionRender: [light.rendered, heavy.rendered].map(({ documents, bytes, parses }) => ({ documents, bytes, parses })), adoptionBytesByTable: [light.adoption, heavy.adoption].map(({ tables }) => Object.fromEntries(tables)) })}`,
    );
    lines.push(
      `note ${JSON.stringify({ item: "R2", compiledPages: [few.pages, many.pages], endBytes: [few.end.bytes, many.end.bytes], bytesByTable: [few.end, many.end, few.drawn, many.drawn].map(({ tables }) => Object.fromEntries(tables)) })}`,
    );
    return { lines, flat };
  }
}

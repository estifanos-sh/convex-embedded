import { type Infer, v, type Value } from "convex/values";

import { Value as Cloned } from "../../client/value";

import { Minted } from "../../lib/minted";
import { Pointer } from "../../lib/pointer";
import type { Base } from "../../sequence/diff";
import { Id } from "../../sequence/id";
import type { Step } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { Members } from "../../sequence/v2/keyed";
import { Meter } from "../meter";
import type { QueryCtx } from "../server";
import { Lineage } from "./lineage";
import type { Reach } from "./reach";
import type { Windowed } from "./windowed";
import type { Lookup, Unhosted as UnhostedLaw } from "../../../../../docs/spec/fields/lineage.yaml";

/** A hosted id the run wrote and could not name by its lineage, at its pointer from the row. */
export const unnamedValidator = v.object({ path: v.string(), table: v.string(), id: v.string() });
export type Unnamed = Infer<typeof unnamedValidator>;

type Read = Pick<Base, "map" | "cell" | "set" | "values">;

interface Pool {
  readonly held: readonly string[];
  named?: Map<string, string>;
}

/** {@link UnhostedLaw}, {@link Lookup} */
export class Unhosted {
  static async of(
    this: void,
    ctx: QueryCtx,
    reach: Reach,
    kind: Kind,
    windowed: Windowed | undefined,
    written: Value,
    unnamed: readonly Unnamed[],
  ): Promise<Value> {
    const pools = await reach.read((field) => {
      const read: Read = windowed?.on(field) ?? field;
      const shared = new Map<string, Pool>();
      return unnamed.map(({ path }) =>
        Unhosted.#pool(read, kind, written, Pointer.parts(path).slice(1), shared),
      );
    });
    const minted = new Map<string, { table: string; lineage: string }>();
    for (const pool of new Set(pools))
      for (const held of pool.held) {
        const table = Minted.owner(held);
        if (table !== undefined) minted.set(held, { table, lineage: held });
      }
    const rows = [...minted.values()];
    const hosted = rows.length === 0 ? [] : await new Lineage(ctx.db).hosted(rows);
    const found = new Map(rows.map(({ lineage }, at) => [lineage, hosted[at] ?? null]));
    const lineages: (string | undefined)[] = unnamed.map(({ id }, at) => {
      const pool = pools[at];
      if (pool === undefined) return undefined;
      pool.named ??= Unhosted.#named(pool, found);
      return pool.named.get(id);
    });
    const rest = unnamed.flatMap((ref, at) => (lineages[at] === undefined ? [{ ref, at }] : []));
    if (rest.length > 0) {
      await new Meter(ctx).hold({ databaseQueries: rest.length, documentsRead: rest.length });
      const inserted = await new Lineage(ctx.db).of(rest.map(({ ref }) => ref));
      rest.forEach(({ at }, index) => {
        lineages[at] = inserted[index];
      });
    }
    const root: { [key: string]: Value } = { written: Cloned.clone(written) };
    unnamed.forEach(({ path, id }, at) => {
      const lineage = lineages[at] ?? id;
      if (lineage !== id)
        Pointer.write(root, `/written/${Pointer.parts(path).slice(1).join("/")}`, lineage);
    });
    return root.written ?? written;
  }

  static #named(
    this: void,
    pool: Pool,
    found: ReadonlyMap<string, string | null>,
  ): Map<string, string> {
    const named = new Map<string, string>();
    for (const held of pool.held) {
      const hosted = found.has(held) ? found.get(held) : held;
      if (typeof hosted !== "string") continue;
      if (hosted !== held || !named.has(hosted)) named.set(hosted, held);
    }
    return named;
  }

  static #pool(
    this: void,
    read: Read,
    kind: Kind,
    written: Value,
    tokens: readonly string[],
    shared: Map<string, Pool>,
  ): Pool {
    let path: Step[] = [];
    let at: Kind | undefined = kind;
    let node: Value | undefined = written;
    let tree: { readonly path: Step[]; readonly kind: Kind } | undefined;
    for (const [index, token] of tokens.entries()) {
      if (at === undefined) return { held: [] };
      const rest = tokens.slice(index + 1);
      switch (at.kind) {
        case "map": {
          node = Unhosted.#child(node, token);
          if (tree !== undefined && token === "children") {
            path = [...tree.path];
            at = tree.kind;
            continue;
          }
          const nested = Schema.field(at, token);
          if (nested === undefined)
            return Unhosted.#plain([read.map(path).get(token) ?? null], rest);
          path.push({ key: token });
          at = nested;
          continue;
        }
        case "cell":
          return Unhosted.#plain([read.cell(path) ?? null], tokens.slice(index));
        case "set":
          return Unhosted.#shared(shared, path, rest, () =>
            read.set(path).flatMap((leaf) => {
              const member = Members.member(leaf);
              return member === undefined ? [] : [member];
            }),
          );
        case "list":
        case "tree": {
          if (Schema.plain(at))
            return Unhosted.#shared(shared, path, rest, () => {
              const values: Value[] = [];
              read.values(path, (value) => values.push(value));
              return values;
            });
          node = Unhosted.#child(node, token);
          const item = Values.get(node ?? null, "_id");
          const id = typeof item === "string" ? Id.parse(item) : undefined;
          if (id === undefined) return { held: [] };
          if (at.kind === "tree") tree = { path: [...path], kind: at };
          path.push({ item: id });
          at = Schema.item(at);
          continue;
        }
        default:
          return { held: [] };
      }
    }
    return at?.kind === "cell" ? Unhosted.#plain([read.cell(path) ?? null], []) : { held: [] };
  }

  static #shared(
    this: void,
    shared: Map<string, Pool>,
    path: readonly Step[],
    rest: readonly string[],
    values: () => readonly Value[],
  ): Pool {
    const key = JSON.stringify([
      path.map((step) => ("key" in step ? step.key : step.item.text)),
      rest,
    ]);
    let pool = shared.get(key);
    if (pool === undefined) {
      pool = Unhosted.#plain(values(), rest);
      shared.set(key, pool);
    }
    return pool;
  }

  static #plain(this: void, values: readonly Value[], rest: readonly string[]): Pool {
    const held: string[] = [];
    for (const value of values) {
      let at: Value | undefined = value;
      for (const token of rest) at = Unhosted.#child(at, token);
      if (typeof at === "string") held.push(at);
    }
    return { held };
  }

  static #child(this: void, value: Value | undefined, token: string): Value | undefined {
    if (Array.isArray(value)) return value[Number(token)];
    return Values.object(value ?? null)?.[token];
  }
}

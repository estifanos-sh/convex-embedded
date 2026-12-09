/**
 * {@link Cost}, {@link Projected}: a join of `n` and `10n` posts, each `{ ...post, author }`, its
 * open and a one-row change answered through `Answer.of`; counts the change's bytes, the open's
 * against its result's, and whether a join whose result is about 10 MiB is answered.
 */
import { componentsGeneric } from "convex/server";
import { v } from "convex/values";

import { defineEmbeddedSchema, replicatedTable } from "../../src/schema";
import { DocumentSize } from "../../src/lib/size";
import { Answer, type Answered } from "../../src/server/answer";
import type { EmbeddedComponent } from "../../src/server/define";
import { Computed } from "../../src/server/computed";
import { Installation } from "../../src/server/installation";
import type { QueryRow } from "../../src/server/query";
import type { Cost, Projected } from "../../../../docs/spec/sync/pages.yaml";

const USERS = 10;

type Post = { _id: string; _creationTime: number; user: string; body: string };
type User = { _id: string; _creationTime: number; name: string };

export class JoinCost {
  static #installation(): Installation {
    const component: EmbeddedComponent = componentsGeneric().embedded as never;
    return new Installation({
      component,
      schema: new Computed(
        defineEmbeddedSchema({
          users: replicatedTable({ name: v.string() }),
          posts: replicatedTable({ user: v.string(), body: v.string() }),
        }),
      ),
    });
  }

  static #ctx(): never {
    const fake = {
      db: { system: { normalizeId: () => null, get: async () => null } },
      storage: { getUrl: async () => null },
      meta: {
        getFunctionMetadata: async () => ({ name: "posts:joined", visibility: "public" }),
      },
    };
    return fake as never;
  }

  static async #answer(
    users: readonly User[],
    posts: readonly Post[],
    ask: { known: ArrayBuffer; whole: boolean; result?: string },
  ): Promise<{ answered: Answered; result: number }> {
    const byId = new Map(users.map((user) => [user._id, user]));
    const value = posts.map((post) => ({ ...post, author: byId.get(post.user) ?? null }));
    const rows: QueryRow[] = [
      ...posts.map((fields) => ({ table: "posts", rowId: fields._id, fields, mergeFields: [] })),
      ...users.map((fields) => ({ table: "users", rowId: fields._id, fields, mergeFields: [] })),
    ];
    const answered = await Answer.of(
      JoinCost.#ctx(),
      JoinCost.#installation(),
      value,
      rows,
      Answer.disclosed(value, rows),
      [],
      ask,
    );
    return { answered, result: DocumentSize.value(value) };
  }

  static #rows(posts: number, body: number): { users: User[]; posts: Post[] } {
    return {
      users: Array.from({ length: USERS }, (_, at) => ({
        _id: `users|${at}`,
        _creationTime: at,
        name: `user ${at}`,
      })),
      posts: Array.from({ length: posts }, (_, at) => ({
        _id: `posts|${at}`,
        _creationTime: at,
        user: `users|${at % USERS}`,
        body: String(at).padEnd(body, "x"),
      })),
    };
  }

  static async run(n: number): Promise<{ open: number; result: number; change: number }> {
    const { users, posts } = JoinCost.#rows(n, 200);
    const empty = new ArrayBuffer(0);
    const opened = await JoinCost.#answer(users, posts, { known: empty, whole: true });
    const first = await JoinCost.#answer(users, posts, { known: empty, whole: false });
    const edited = posts.map((post, at) => (at === n >> 1 ? { ...post, body: "edited" } : post));
    const changed = await JoinCost.#answer(users, edited, {
      known: first.answered.prints,
      whole: false,
      result: first.answered.resultHash,
    });
    return {
      open: DocumentSize.value(opened.answered),
      result: opened.result,
      change: DocumentSize.value(changed.answered) - changed.answered.prints.byteLength,
    };
  }

  /** A join whose result is about 10 MiB, as Convex returns it: answered, or the refusal's text. */
  static async large(): Promise<{ result: number; answer: number | string }> {
    const { users, posts } = JoinCost.#rows(500, 20_000);
    try {
      const { answered, result } = await JoinCost.#answer(users, posts, {
        known: new ArrayBuffer(0),
        whole: true,
      });
      return { result, answer: DocumentSize.value(answered) };
    } catch (error) {
      return { result: DocumentSize.value(posts), answer: String(error) };
    }
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const [small, large] = [await JoinCost.run(50), await JoinCost.run(500)];
    const big = await JoinCost.large();
    const gates = [
      [
        "J1",
        "join change",
        "bytes a one-row change less its 8 B a returned row",
        small.change,
        large.change,
        1.6,
      ],
      [
        "J2",
        "join open",
        "open bytes over result bytes (x1000)",
        Math.round((1000 * small.open) / small.result),
        Math.round((1000 * large.open) / large.result),
        1.6,
      ],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = item === "J1" ? atM <= at * most : atM <= 1000 * 1.2;
      return `gate ${JSON.stringify({ item, gate: `${name} (TS)`, unit, n: 50, m: 500, at, atM, bound: item === "J1" ? `<= ${most}x` : "<= 1.2x", pass })}`;
    });
    const answered = typeof big.answer === "number";
    lines.push(
      `gate ${JSON.stringify({ item: "J3", gate: "join of 10 MiB (TS)", unit: "answer bytes", result: big.result, answer: big.answer, bound: "answered", pass: answered })}`,
    );
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}

/**
 * `walker keyrings`: the keyrings product check's forged and honest appends over the component's
 * registered `append` on the oracle's versioned store, where a throw discards its call whole as
 * Convex does ({@link Attributed}, {@link Appended}). At `members` accounts: an audience of every
 * account, a forged `Remove` and a forged `Key` refused, then the owner's honest `Remove` and
 * re-key admitted; and in the owner's account log a `Reset` by its recovery member, which leaves
 * joined only that member and the device it keeps, so a later entry of the call a dismissed device
 * signs is refused with every entry before it, and the call without it is admitted. Counts the
 * documents each append reads and writes.
 */
import { Hex } from "../../src/lib/digest";
import type { Op } from "../../src/lib/sealed";
import { append } from "../../src/component/keyrings";
import { Versions, type Ctx } from "../oracle/store";
import { Ring, type Wrapped } from "../ring";
import { Signer } from "../signer";
import type { Appended, Attributed } from "../../../../docs/spec/sync/keys.yaml";

const ZERO = new Uint8Array(32);
const MEMBERS = 200;

type Counts = { read: number; written: number };
type Outcome = { admitted: boolean; refusal?: string; counts: Counts };

interface Account {
  readonly user: string;
  readonly signer: Signer;
  readonly ring: Ring;
  readonly public: Uint8Array;
}

const random = (length: number): Uint8Array => crypto.getRandomValues(new Uint8Array(length));
const account = (each: Account, recipient?: Uint8Array): Op => ({
  op: "add",
  member: { kind: "account", key: Hex.decode(each.ring.root) ?? ZERO },
  ...(recipient === undefined ? {} : { recipient }),
});
const device = (signer: Signer): Op => ({
  op: "add",
  member: { kind: "device", key: signer.key },
});

class Scan implements AsyncIterable<unknown> {
  constructor(
    private readonly inner: ReturnType<Ctx["db"]["query"]>,
    private readonly counts: Counts,
  ) {}

  withIndex(index: string, range?: (q: unknown) => unknown): this {
    this.inner.withIndex(index, range);
    return this;
  }

  order(direction: "asc" | "desc"): this {
    this.inner.order(direction);
    return this;
  }

  async *[Symbol.asyncIterator](): AsyncGenerator<unknown> {
    for await (const doc of this.inner) {
      this.counts.read += 1;
      yield doc;
    }
  }

  async first(): Promise<unknown> {
    for await (const doc of this) return doc;
    return null;
  }

  async unique(): Promise<unknown> {
    return await this.first();
  }

  async collect(): Promise<unknown[]> {
    const out: unknown[] = [];
    for await (const doc of this) out.push(doc);
    return out;
  }

  async take(n: number): Promise<unknown[]> {
    const out: unknown[] = [];
    if (n <= 0) return out;
    for await (const doc of this) {
      out.push(doc);
      if (out.length >= n) break;
    }
    return out;
  }
}

export class KeyringAppends {
  readonly #store = new Versions();
  readonly #lines: string[] = [];
  #failed = 0;

  static async run(members = MEMBERS): Promise<boolean> {
    const run = new KeyringAppends();
    await run.#walk(members);
    for (const line of run.#lines) process.stdout.write(`${line}\n`);
    return run.#failed === 0;
  }

  /** One `append` call as `user`, in one transaction the store discards whole when it throws. */
  async #append(
    user: string,
    call: { root?: string; entries: ArrayBuffer[]; wraps?: Wrapped[] },
  ): Promise<Outcome> {
    const counts = { read: 0, written: 0 };
    const handler: unknown = Reflect.get(Object(append), "_handler");
    if (typeof handler !== "function") throw new TypeError("keyrings: append has no handler");
    try {
      await this.#store.write(async (ctx) => {
        const db = {
          ...ctx.db,
          query: (table: string) => new Scan(ctx.db.query(table), counts),
          get: async (table: string, id?: string) => {
            const held = await ctx.db.get(table, id);
            if (held !== null) counts.read += 1;
            return held;
          },
          insert: async (table: string, value: Record<string, unknown>) => {
            counts.written += 1;
            return await ctx.db.insert(table, value);
          },
          patch: async (table: string, id: string, value: Record<string, unknown>) => {
            counts.written += 1;
            await ctx.db.patch(table, id, value);
          },
          delete: async (table: string, id: string) => {
            counts.written += 1;
            await ctx.db.delete(table, id);
          },
        };
        const scheduler = { runAfter: async () => "job" };
        await Promise.resolve(
          Reflect.apply(handler, undefined, [
            { ...ctx, db, scheduler },
            { principal: user, wraps: [], senders: [], ...call },
          ]),
        );
      });
      return { admitted: true, counts };
    } catch (error) {
      return { admitted: false, refusal: String(error), counts };
    }
  }

  #expect(what: string, outcome: Outcome, admitted: boolean): void {
    const pass = outcome.admitted === admitted;
    if (!pass) this.#failed += 1;
    this.#lines.push(
      `keyrings ${JSON.stringify({ what, admitted: outcome.admitted, expected: admitted, ...outcome.counts, pass, ...(outcome.refusal === undefined ? {} : { refusal: outcome.refusal.split("\n")[0] }) })}`,
    );
  }

  /** The documents of `table` the newest version holds. */
  #held(table: string): number {
    return this.#store.count(table);
  }

  async #walk(members: number): Promise<void> {
    const accounts: Account[] = [];
    for (let at = 0; at < members; at += 1) {
      const signer = await Signer.open();
      const ring = new Ring();
      ring.signer = signer;
      const each = { user: `user${at}`, signer, ring, public: random(32) };
      const chained = await ring.chain(
        {
          op: "root",
          name: { kind: "account", user: each.user },
          member: { kind: "device", key: signer.key },
        },
        ring.rekey(),
      );
      const rooted = await this.#append(each.user, {
        entries: chained,
        wraps: [ring.wrap("device", Hex.encode(signer.key), random(32))],
      });
      if (!rooted.admitted) {
        this.#expect(`account ${at} rooted`, rooted, true);
        return;
      }
      accounts.push(each);
    }
    const [owner, removed, joining, forger] = [
      accounts[0],
      accounts[1],
      accounts[members - 1],
      accounts[2],
    ];
    if (owner === undefined || removed === undefined || joining === undefined) return;
    if (forger === undefined) return;

    const audience = new Ring();
    audience.signer = owner.signer;
    audience.anchor = { length: owner.ring.length, tip: owner.ring.tip };
    const named = accounts.slice(0, -1);
    const created = await audience.chain(
      {
        op: "root",
        name: { kind: "audience", table: "teams", row: `walker-${members}` },
        member: { kind: "account", key: Hex.decode(owner.ring.root) ?? ZERO },
      },
      ...named.slice(1).map((each) => account(each)),
    );
    created.push(...(await audience.chain(audience.rekey())));
    this.#expect(
      `an audience of ${named.length} created`,
      await this.#append(owner.user, {
        entries: created,
        wraps: named.map((each) => audience.wrap("account", each.ring.root, each.public)),
      }),
      true,
    );
    this.#expect(
      "a member added",
      await this.#append(owner.user, {
        root: audience.root,
        entries: await audience.chain(account(joining, joining.public)),
        wraps: [audience.wrap("account", joining.ring.root, joining.public)],
      }),
      true,
    );

    const forged = async (what: string, op: () => Op): Promise<void> => {
      const { tip, length, key } = audience;
      audience.signer = await Signer.open();
      const chained = await audience.chain(op());
      audience.signer = owner.signer;
      audience.tip = tip;
      audience.length = length;
      audience.key = key;
      const entries = this.#held("entries");
      const outcome = await this.#append(forger.user, { root: audience.root, entries: chained });
      this.#expect(what, outcome, false);
      if (this.#held("entries") !== entries) {
        this.#failed += 1;
        this.#lines.push(`keyrings ${what} wrote ${this.#held("entries") - entries} entries`);
      }
    };
    await forged("a Remove signed by no device of its signer's", () => ({
      op: "remove",
      member: { kind: "account", key: Hex.decode(joining.ring.root) ?? ZERO },
    }));
    await forged("a Key signed by no device of its signer's", () => audience.rekey());

    const remaining = accounts.filter((each) => each !== removed);
    const removal = await audience.chain({
      op: "remove",
      member: { kind: "account", key: Hex.decode(removed.ring.root) ?? ZERO },
    });
    removal.push(...(await audience.chain(audience.rekey())));
    this.#expect(
      "the owner's Remove and re-key after both forged",
      await this.#append(owner.user, {
        root: audience.root,
        entries: removal,
        wraps: remaining.map((each) => audience.wrap("account", each.ring.root, each.public)),
      }),
      true,
    );

    const ring = owner.ring;
    const [dropped, recovery, keep, mid, later, last] = await Promise.all(
      Array.from({ length: 6 }, async () => await Signer.open()),
    );
    if (
      dropped === undefined ||
      recovery === undefined ||
      keep === undefined ||
      mid === undefined ||
      later === undefined ||
      last === undefined
    )
      return;
    const signed = async (signer: Signer, ...ops: Op[]): Promise<ArrayBuffer[]> => {
      ring.signer = signer;
      return await ring.chain(...ops);
    };
    this.#expect(
      "a device and the recovery member added",
      await this.#append(owner.user, {
        root: ring.root,
        entries: await signed(owner.signer, device(dropped), {
          op: "add",
          member: { kind: "recovery", key: recovery.key },
        }),
      }),
      true,
    );
    const reset = [
      ...(await signed(
        recovery,
        { op: "reset", keep: keep.key },
        device(mid),
        { op: "remove", member: { kind: "device", key: mid.key } },
        device(mid),
      )),
      ...(await signed(keep, device(later))),
    ];
    const { tip, length } = ring;
    const back = (): void => {
      ring.tip = tip;
      ring.length = length;
    };
    const entries = this.#held("entries");
    this.#expect(
      "a Reset's call whose last entry a device it dismissed signs",
      await this.#append(owner.user, {
        root: ring.root,
        entries: [...reset, ...(await signed(owner.signer, device(last)))],
      }),
      false,
    );
    if (this.#held("entries") !== entries) {
      this.#failed += 1;
      this.#lines.push(`keyrings a refused Reset call wrote ${this.#held("entries") - entries}`);
    }
    back();
    this.#expect(
      "the Reset's call without it",
      await this.#append(owner.user, { root: ring.root, entries: reset }),
      true,
    );
    this.#expect(
      "an Add the dismissed device signs after the Reset",
      await this.#append(owner.user, {
        root: ring.root,
        entries: await signed(owner.signer, device(last)),
      }),
      false,
    );
    back();
    this.#expect(
      "a Key the dropped device signs after the Reset",
      await this.#append(owner.user, {
        root: ring.root,
        entries: await signed(dropped, ring.rekey()),
      }),
      false,
    );
    back();
    this.#expect(
      "an Add the kept device signs after the Reset",
      await this.#append(owner.user, {
        root: ring.root,
        entries: await signed(keep, device(dropped)),
      }),
      true,
    );
  }
}

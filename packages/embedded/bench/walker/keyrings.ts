/**
 * `walker keyrings`: the keyrings product check's forged and honest appends over the component's
 * registered `append` on the oracle's versioned store, where a throw discards its call whole as
 * Convex does ({@link Attributed}, {@link Appended}). At `members` accounts: an audience of every
 * account, a forged `Remove` and a forged `Key` refused, then the owner's honest `Remove` and
 * re-key admitted; and in the owner's account log a `Reset` by its recovery member, which leaves
 * joined only that member and the device it keeps, so a later entry of the call a dismissed device
 * signs is refused with every entry before it, and the call without it is admitted. Counts the
 * documents each append reads and writes. The directory rows the account's devices write, a row's
 * principal its partition key and the log's its user as the product sends each, go at the commit
 * of the `Reset` that dismisses or the `Remove` that removes their device, with its published
 * public, and no other row does ({@link Admitted}, {@link Requested}).
 */
import { Hex } from "../../src/lib/digest";
import { LIMITS } from "../../src/lib/limits";
import { Partition } from "../../src/lib/partition";
import { Published } from "../../src/lib/published";
import { type Op, type Public, writePublic } from "../../src/lib/sealed";
import { Writer } from "../../src/lib/writer";
import * as directory from "../../src/component/directory";
import { append, entries, escrow, join } from "../../src/component/keyrings";
import { Keyrings } from "../../src/component/keyring";
import { Versions, type Ctx } from "../oracle/store";
import { Ring, type Wrapped, published, wrapping } from "../ring";
import { Signer } from "../signer";
import type { Appended, Attributed, Invited, Paged } from "../../../../docs/spec/sync/keys.yaml";
import type { Suited } from "../../../../docs/spec/fields/sealed.yaml";
import type { Admitted } from "../../../../docs/spec/sync/peers.yaml";
import type { Requested } from "../../../../docs/spec/sync/seal.yaml";

const ZERO = new Uint8Array(32);
const MEMBERS = 200;
/** The entries, wraps or staged `Remove`s a device sends a call ({@link Paged}). */
const PAGE = LIMITS.indexRanges / 4;

/** Documents read and written, and index ranges read: each query's range and each `get`. */
type Counts = { read: number; written: number; ranges: number };
type Outcome = { admitted: boolean; refusal?: string; counts: Counts };
type Call = {
  root?: string;
  entries: ArrayBuffer[];
  wraps?: Wrapped[];
  stage?: { key: string; device: string; entries: ArrayBuffer[] };
  invite?: { token: string; escrow?: { key: string; bytes: ArrayBuffer } };
  escrows?: Array<{ invite: string; key: string; bytes: ArrayBuffer }>;
};

interface Account {
  readonly user: string;
  readonly signer: Signer;
  readonly ring: Ring;
  readonly public: Uint8Array;
}

const random = (length: number): Uint8Array => crypto.getRandomValues(new Uint8Array(length));
const ED25519 = { name: "Ed25519" } as const;
/** What a join's proof is signed under: `INVITED` of `crates/seal/src/invite.rs`. */
const INVITED = new TextEncoder().encode("convex-embedded/seal/invited\0");

/** An invite's key pair: its public half the `Invite` names, its secret the link's alone. */
class Invitation {
  private constructor(
    readonly key: Uint8Array,
    private readonly secret: CryptoKey,
  ) {}

  static async open(): Promise<Invitation> {
    const pair = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    return new Invitation(
      new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey)),
      pair.privateKey,
    );
  }

  /** {@link Invited}: a join's proof, over the `Invite`'s digest and the joining account. */
  async prove(invite: Uint8Array, account: Uint8Array): Promise<ArrayBuffer> {
    const message = new Uint8Array(INVITED.length + 64);
    message.set(INVITED);
    message.set(invite, INVITED.length);
    message.set(account, INVITED.length + 32);
    return await crypto.subtle.sign(ED25519, this.secret, message);
  }
}
const account = (each: Account, recipient?: Uint8Array): Op => ({
  op: "add",
  via: [],
  member: { kind: "account", key: Hex.decode(each.ring.root) ?? ZERO },
  ...(recipient === undefined ? {} : { recipient }),
});
const device = (signer: Signer): Op => ({
  op: "add",
  via: [],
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
    this.counts.ranges += 1;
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
    return run.#failed === 0 && (await KeyringAppends.rooms());
  }

  /** {@link Invited}: the invite seeds alone, over a store of their own. */
  static async rooms(): Promise<boolean> {
    const run = new KeyringAppends();
    await run.#rooms();
    for (const line of run.#lines) process.stdout.write(`${line}\n`);
    return run.#failed === 0;
  }

  /** One call of a component function's handler, its writes discarded whole when it throws. */
  async #call(fn: unknown, args: Record<string, unknown>): Promise<Outcome & { value?: unknown }> {
    const counts = { read: 0, written: 0, ranges: 0 };
    const handler: unknown = Reflect.get(Object(fn), "_handler");
    if (typeof handler !== "function") throw new TypeError("keyrings: a function has no handler");
    let value: unknown;
    try {
      await this.#store.write(async (ctx) => {
        value = await Promise.resolve(Reflect.apply(handler, undefined, [ctx, args]));
      });
      return { admitted: true, counts, value };
    } catch (error) {
      return { admitted: false, refusal: String(error), counts };
    }
  }

  /**
   * {@link Invited}: what `fields.push` does for a record whose membership insert names its own
   * caller: the component's admission of that caller's filed join.
   */
  async #admit(principal: string, table: string, row: string): Promise<Outcome> {
    const counts = { read: 0, written: 0, ranges: 0 };
    let admitted = false;
    try {
      await this.#store.write(async (ctx) => {
        const keyrings: unknown = Reflect.construct(Keyrings, [ctx]);
        const admit: unknown = Reflect.get(Object(keyrings), "admit");
        if (typeof admit !== "function") throw new TypeError("keyrings: no admit");
        admitted =
          (await Promise.resolve(Reflect.apply(admit, keyrings, [ctx, principal, table, row]))) ===
          true;
      });
      return { admitted, counts };
    } catch (error) {
      return { admitted: false, refusal: String(error), counts };
    }
  }

  /**
   * {@link Invited}: an invite a member mints, a join asked before its `Invite` is ordered waiting
   * on it, its join filed, admitted by the application's join and completed by the joiner's own
   * `Invited`; a phished join, a forwarded link, a replayed
   * proof, an escrow asked before the application's join and an `Invited` past a `Remove`, each
   * refused.
   */
  async #rooms(): Promise<void> {
    const accounts = await this.#accounts(4);
    const [alice, bob, carol, mallory] = accounts ?? [];
    if (alice === undefined || bob === undefined || carol === undefined || mallory === undefined)
      return;
    const root = (each: Account): Uint8Array => Hex.decode(each.ring.root) ?? ZERO;
    const anchored = (each: Account) => ({ length: each.ring.length, tip: each.ring.tip });
    const audience = new Ring();
    audience.signer = alice.signer;
    audience.anchor = anchored(alice);
    const row = "room";
    this.#expect(
      "an audience rooted",
      await this.#append(alice.user, {
        entries: await audience.chain({
          op: "root",
          name: { kind: "audience", table: "teams", row },
          member: { kind: "account", key: root(alice) },
        }),
      }),
      true,
    );
    const keyed = await audience.chain(audience.rekey());
    const filed = {
      ...audience.wrap("account", alice.ring.root, alice.public),
      filed: true as const,
    };
    this.#expect(
      "its first generation keyed",
      await this.#append(alice.user, {
        root: audience.root,
        entries: keyed,
        wraps: [filed],
        stage: {
          key: Hex.encode(audience.key ?? ZERO),
          device: Hex.encode(alice.signer.key),
          entries: [],
        },
      }),
      true,
    );
    const invitation = await Invitation.open();
    const token = Hex.encode(random(16));
    const escrowed = { key: Hex.encode(audience.key ?? ZERO), bytes: wrapping() };
    const unordered = await this.#call(escrow, { principal: bob.user, token });
    this.#expect(
      "a join asked before its Invite is ordered: the escrow read answers null, held to wait",
      { ...unordered, admitted: unordered.admitted && unordered.value === null },
      true,
    );
    this.#expect(
      "an Invite registering its token and escrow",
      await this.#append(alice.user, {
        root: audience.root,
        entries: await audience.chain({
          op: "invite",
          key: invitation.key,
          recipient: published(),
        }),
        invite: { token, escrow: escrowed },
      }),
      true,
    );
    const invite = audience.tip;
    const ordered = await this.#call(escrow, { principal: bob.user, token });
    const named: unknown = ordered.value;
    this.#expect(
      "that read once its Invite is ordered: the audience it names",
      {
        ...ordered,
        admitted:
          ordered.admitted &&
          typeof named === "object" &&
          named !== null &&
          Reflect.get(named, "root") === audience.root &&
          Reflect.get(named, "invite") === Hex.encode(invite),
      },
      true,
    );
    const escrowedKey = audience.key;
    const rekey = await audience.chain(audience.rekey());
    const rekeyed = {
      ...audience.wrap("account", alice.ring.root, alice.public),
      filed: true as const,
    };
    this.#expect(
      "stale escrow: a Key removing nobody escrows the live invite at its generation",
      await this.#append(alice.user, {
        root: audience.root,
        entries: rekey,
        wraps: [rekeyed],
        stage: {
          key: Hex.encode(audience.key ?? ZERO),
          device: Hex.encode(alice.signer.key),
          entries: [],
        },
        escrows: [
          {
            invite: Hex.encode(invite),
            key: Hex.encode(audience.key ?? ZERO),
            bytes: wrapping(),
          },
        ],
      }),
      true,
    );
    this.#expect(
      "an escrow beside no Key",
      await this.#append(alice.user, {
        root: audience.root,
        entries: [],
        escrows: [
          {
            invite: Hex.encode(invite),
            key: Hex.encode(escrowedKey ?? ZERO),
            bytes: wrapping(),
          },
        ],
      }),
      false,
    );
    const sealer = random(32);
    this.#expect(
      "a sealer added",
      await this.#append(alice.user, {
        root: audience.root,
        entries: await audience.chain({
          op: "add",
          via: [],
          member: { kind: "sealer", key: sealer },
          recipient: random(32),
        }),
      }),
      true,
    );
    this.#expect(
      "a sealer removed",
      await this.#append(alice.user, {
        root: audience.root,
        entries: await audience.chain({ op: "remove", member: { kind: "sealer", key: sealer } }),
      }),
      true,
    );
    this.#expect(
      "a sealer's Remove voids no invite: only an account's does, as the verifier reads it",
      await this.#call(escrow, { principal: bob.user, token }),
      true,
    );
    const filing = async (each: Account, proof: ArrayBuffer) =>
      await this.#call(join, {
        principal: each.user,
        token,
        account: each.ring.root,
        proof,
      });
    const stranger = await Invitation.open();
    this.#expect(
      "phished join: a proof no invite key made",
      await filing(mallory, await stranger.prove(invite, root(mallory))),
      false,
    );
    this.#expect(
      "phished join: a proof made for another account",
      await filing(mallory, await invitation.prove(invite, root(bob))),
      false,
    );
    this.#expect(
      "honest join filed",
      await filing(bob, await invitation.prove(invite, root(bob))),
      true,
    );
    this.#expect(
      "forwarded link: another account's join of a filed invite",
      await filing(carol, await invitation.prove(invite, root(carol))),
      false,
    );
    const early = await this.#call(escrow, { principal: bob.user, token });
    const unescrowed: unknown = early.value;
    this.#expect(
      "escrow asked before the application's join: the audience, no escrow",
      {
        ...early,
        admitted:
          early.admitted &&
          typeof unescrowed === "object" &&
          unescrowed !== null &&
          Reflect.get(unescrowed, "row") === row &&
          Reflect.get(unescrowed, "escrow") === undefined,
      },
      true,
    );
    const reading = async (each: Account, read: Record<string, unknown>) =>
      await this.#call(entries, { principal: each.user, from: 0, count: 100, ...read });
    this.#expect(
      "the joiner reads the audience's log by its invite's token before it is a member",
      await reading(bob, { root: audience.root, token }),
      true,
    );
    this.#expect(
      "a member's account log through the audience by the invite's token",
      await reading(bob, { root: alice.ring.root, via: audience.root, token }),
      true,
    );
    this.#expect(
      "the audience's log of a non-member naming no token: refused",
      await reading(bob, { root: audience.root }),
      false,
    );
    this.#expect(
      "the audience's log by the token of another account's join: refused",
      await reading(carol, { root: audience.root, token }),
      false,
    );
    this.#expect(
      "the audience's log by a token no invite holds: refused",
      await reading(bob, { root: audience.root, token: Hex.encode(random(16)) }),
      false,
    );
    const completion = async (proof: ArrayBuffer, on: Uint8Array = invite): Promise<Outcome> => {
      const ring = new Ring();
      ring.signer = bob.signer;
      ring.anchor = anchored(bob);
      ring.root = audience.root;
      ring.tip = audience.tip;
      ring.length = audience.length;
      ring.key = audience.key;
      const completed = await this.#append(bob.user, {
        root: audience.root,
        entries: await ring.chain({
          op: "invited",
          member: root(bob),
          recipient: bob.public,
          invite: on,
          proof: new Uint8Array(proof),
          inviter: anchored(alice),
        }),
        wraps: [audience.wrap("account", bob.ring.root, bob.public)],
      });
      if (completed.admitted) {
        audience.tip = ring.tip;
        audience.length = ring.length;
      }
      return completed;
    };
    this.#expect(
      "an Invited before the application's join",
      await completion(await invitation.prove(invite, root(bob))),
      false,
    );
    this.#expect(
      "the application's join admits the filed join, in the record's fields.push",
      await this.#admit(bob.user, "teams", row),
      true,
    );
    this.#expect(
      "escrow to another caller",
      await this.#call(escrow, { principal: carol.user, token }),
      false,
    );
    const answered = await this.#call(escrow, { principal: bob.user, token });
    const held: unknown = answered.value;
    this.#expect(
      "escrow answered to the admitted joiner",
      {
        ...answered,
        admitted:
          answered.admitted &&
          typeof held === "object" &&
          held !== null &&
          Reflect.get(held, "invite") === Hex.encode(invite) &&
          Reflect.get(Object(Reflect.get(held, "escrow")), "key") ===
            Hex.encode(audience.key ?? ZERO),
      },
      true,
    );
    const copied = random(32);
    this.#expect(
      "copied Invite: a proof made over another log's invite",
      await completion(await invitation.prove(copied, root(bob)), copied),
      false,
    );
    this.#expect(
      "honest self-completed join: the joiner's own Invited",
      await completion(await invitation.prove(invite, root(bob))),
      true,
    );
    this.#expect(
      "forwarded link: a join of a spent invite",
      await filing(carol, await invitation.prove(invite, root(carol))),
      false,
    );
    await this.#voided(audience, alice, bob, carol);
    await this.#unsuited(alice);
  }

  /**
   * {@link Suited}: the deployment files no entry naming a public of a suite it does not declare,
   * nor one that is not its suite's length, a `Key`'s or an `Invite`'s alike.
   */
  async #unsuited(owner: Account): Promise<void> {
    const audience = new Ring();
    audience.signer = owner.signer;
    audience.anchor = { length: owner.ring.length, tip: owner.ring.tip };
    const device = Hex.encode(owner.signer.key);
    this.#expect(
      "a second audience rooted",
      await this.#append(owner.user, {
        entries: await audience.chain({
          op: "root",
          name: { kind: "audience", table: "teams", row: "suites" },
          member: { kind: "account", key: Hex.decode(owner.ring.root) ?? ZERO },
        }),
      }),
      true,
    );
    const keyed = async (recipient: Public): Promise<Outcome> => {
      const { tip, length, key } = audience;
      const op = audience.rekey();
      const filed = {
        ...audience.wrap("account", owner.ring.root, owner.public),
        filed: true as const,
      };
      const outcome = await this.#append(owner.user, {
        root: audience.root,
        entries: await audience.chain(op.op === "key" ? { ...op, recipient } : op),
        wraps: [filed],
        stage: { key: Hex.encode(audience.key ?? ZERO), device, entries: [] },
      });
      if (!outcome.admitted) {
        audience.tip = tip;
        audience.length = length;
        audience.key = key;
      }
      return outcome;
    };
    const refused = (outcome: Outcome): Outcome => ({
      ...outcome,
      admitted: !outcome.admitted && (outcome.refusal ?? "").includes("unsuited"),
    });
    this.#expect(
      "a Key naming a public of an undeclared suite: refused unsuited",
      refused(await keyed({ suite: 3, key: random(1216) })),
      true,
    );
    this.#expect(
      "a Key naming a public that is not its suite's length: refused unsuited",
      refused(await keyed({ suite: 2, key: random(32) })),
      true,
    );
    this.#expect("a Key naming a public of the declared suite", await keyed(published()), true);
    const { tip, length } = audience;
    const invited = await this.#append(owner.user, {
      root: audience.root,
      entries: await audience.chain({
        op: "invite",
        key: (await Invitation.open()).key,
        recipient: { suite: 3, key: random(1216) },
      }),
      invite: {
        token: Hex.encode(random(16)),
        escrow: { key: Hex.encode(audience.key ?? ZERO), bytes: wrapping() },
      },
    });
    if (!invited.admitted) {
      audience.tip = tip;
      audience.length = length;
    }
    this.#expect(
      "an Invite naming a public of an undeclared suite: refused unsuited",
      refused(invited),
      true,
    );
  }

  /**
   * {@link Invited}: a `Remove` of an account voids every invite before it whether a call appends
   * it or a `Key` lands it from its staged run, and a run removing a sealer alone voids none.
   */
  async #voided(audience: Ring, owner: Account, member: Account, joiner: Account): Promise<void> {
    const device = Hex.encode(owner.signer.key);
    const invitation = await Invitation.open();
    const token = Hex.encode(random(16));
    const sealer = random(32);
    const minted = await audience.chain({
      op: "invite",
      key: invitation.key,
      recipient: published(),
    });
    const invite = audience.tip;
    const seated = await audience.chain({
      op: "add",
      via: [],
      member: { kind: "sealer", key: sealer },
      recipient: random(32),
    });
    this.#expect(
      "a second Invite, a sealer added beside it",
      await this.#append(owner.user, {
        root: audience.root,
        entries: [...minted, ...seated],
        invite: { token, escrow: { key: Hex.encode(audience.key ?? ZERO), bytes: wrapping() } },
      }),
      true,
    );
    const staged = async (what: string, removed: Op, kept: Account[]): Promise<Op> => {
      const removes = await audience.chain(removed);
      const key = audience.rekey();
      this.#expect(
        `${what} staged ahead of its Key`,
        await this.#append(owner.user, {
          root: audience.root,
          entries: [],
          wraps: kept.map((each) => ({
            ...audience.wrap("account", each.ring.root, each.public),
            filed: true as const,
          })),
          stage: { key: Hex.encode(audience.key ?? ZERO), device, entries: removes },
        }),
        true,
      );
      return key;
    };
    const landed = async (...ops: Op[]): Promise<Outcome> =>
      await this.#append(owner.user, {
        root: audience.root,
        entries: await audience.chain(...ops),
        stage: { key: Hex.encode(audience.key ?? ZERO), device, entries: [] },
      });
    const live = async (): Promise<Outcome> =>
      await this.#call(escrow, { principal: joiner.user, token });
    const unsealed = await staged(
      "a sealer's Remove",
      { op: "remove", member: { kind: "sealer", key: sealer } },
      [owner, member],
    );
    this.#expect("the Key that lands a sealer's Remove", await landed(unsealed), true);
    this.#expect("a staged run removing a sealer alone voids no invite", await live(), true);
    const removed = await staged(
      "an account's Remove",
      { op: "remove", member: { kind: "account", key: Hex.decode(member.ring.root) ?? ZERO } },
      [owner],
    );
    const { tip, length } = audience;
    this.#expect(
      "an Add of a member the log names, on that run's tip: answered as added",
      await landed(account(owner)),
      true,
    );
    audience.tip = tip;
    audience.length = length;
    this.#expect("a staged run no Key has landed voids no invite", await live(), true);
    this.#expect("the Key that lands an account's Remove", await landed(removed), true);
    this.#expect(
      "an account's Remove a Key lands from its staged run voids the invite before it",
      await live(),
      false,
    );
    this.#expect(
      "a join of an invite a staged Remove voided",
      await this.#call(join, {
        principal: joiner.user,
        token,
        account: joiner.ring.root,
        proof: await invitation.prove(invite, Hex.decode(joiner.ring.root) ?? ZERO),
      }),
      false,
    );
  }

  /**
   * {@link Paged}: at each of `sizes` members, an audience rooted with its `Add`s {@link PAGE} a
   * call, its first generation staged {@link PAGE} wraps a call with its `Key` beside the last
   * page, and a re-key staged so: every call within Convex's 4,096 index ranges, each costing what
   * it touches. Beside them, counted and not judged, the shape the keyrings check sent before: a
   * first page staged, then the `Key` with every other wrap in one call.
   */
  static async paged(sizes: readonly number[]): Promise<boolean> {
    let failed = 0;
    for (const members of sizes) {
      const run = new KeyringAppends();
      await run.#pages(members);
      for (const line of run.#lines) process.stdout.write(`${line}\n`);
      failed += run.#failed;
    }
    return failed === 0;
  }

  /** One `append` call as `user`, in one transaction the store discards whole when it throws. */
  async #append(user: string, call: Call): Promise<Outcome> {
    return await this.#appends([{ user, call }]);
  }

  /**
   * `calls` in one transaction, which a run of many accounts' roots takes so the versioned store
   * keeps one version for them all.
   */
  async #appends(calls: ReadonlyArray<{ user: string; call: Call }>): Promise<Outcome> {
    const counts = { read: 0, written: 0, ranges: 0 };
    const handler: unknown = Reflect.get(Object(append), "_handler");
    if (typeof handler !== "function") throw new TypeError("keyrings: append has no handler");
    try {
      await this.#store.write(async (ctx) => {
        const db = {
          ...ctx.db,
          query: (table: string) => new Scan(ctx.db.query(table), counts),
          get: async (table: string, id?: string) => {
            counts.ranges += 1;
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
        for (const { user, call } of calls)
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
      `gate ${JSON.stringify({ gate: `keyrings ${what}`, admitted: outcome.admitted, expected: admitted, ...outcome.counts, pass, ...(outcome.refusal === undefined ? {} : { refusal: outcome.refusal.split("\n")[0] }) })}`,
    );
  }

  /** A public of its own for the device `key`, as it publishes one beside its row. */
  static #public(this: void, key: Uint8Array): Uint8Array<ArrayBuffer> {
    const { suite, key: bytes } = published();
    bytes.fill(0).set(key);
    const out = new Writer();
    writePublic(out, { suite, key: bytes });
    return out.finish().slice();
  }

  /** `user`'s device `key` writing its directory row, as `directory.write` is sent it. */
  async #list(user: string, key: Uint8Array): Promise<Outcome> {
    return await this.#call(directory.write, {
      principal: Partition.encode(user),
      user,
      key: Hex.encode(key),
      replica: Hex.encode(key.slice(0, 16)),
      published: KeyringAppends.#public(key).buffer,
    });
  }

  /** {@link Admitted}, {@link Requested}: whether `user`'s device `key` is listed, and published. */
  async #listed(what: string, user: string, key: Uint8Array, wanted: boolean): Promise<void> {
    const listed = await this.#call(directory.listed, { key: Hex.encode(key) });
    const named = await this.#call(directory.published, {
      principal: Partition.encode(user),
      name: Published.decode(KeyringAppends.#public(key)),
    });
    const seen = {
      listed: listed.value === true,
      published: named.admitted && named.value !== null,
    };
    const pass = listed.admitted && seen.listed === wanted && seen.published === wanted;
    if (!pass) this.#failed += 1;
    this.#lines.push(
      `gate ${JSON.stringify({ gate: `keyrings ${what}`, ...seen, expected: wanted, pass })}`,
    );
  }

  /** The documents of `table` the newest version holds. */
  #held(table: string): number {
    return this.#store.count(table);
  }

  /** `members` accounts, each its log rooted and keyed; none where a root was refused. */
  async #accounts(members: number): Promise<Account[] | undefined> {
    const accounts: Account[] = [];
    const calls: Array<{ user: string; call: Call }> = [];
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
      calls.push({
        user: each.user,
        call: {
          entries: chained,
          wraps: [ring.wrap("device", Hex.encode(signer.key), random(32))],
        },
      });
      accounts.push(each);
    }
    const rooted = await this.#appends(calls);
    if (rooted.admitted) return accounts;
    this.#expect(`${members} accounts rooted`, rooted, true);
    return undefined;
  }

  /** One line for a phase's calls: each admitted, and the most index ranges one spent. */
  #phase(members: number, what: string, outcomes: readonly Outcome[], judged: boolean): void {
    const admitted = outcomes.every((outcome) => outcome.admitted);
    const ranges = Math.max(...outcomes.map((outcome) => outcome.counts.ranges));
    const read = Math.max(...outcomes.map((outcome) => outcome.counts.read));
    const written = outcomes.reduce((sum, outcome) => sum + outcome.counts.written, 0);
    const pass = !judged || (admitted && ranges <= LIMITS.indexRanges);
    if (!pass) this.#failed += 1;
    const refusal = outcomes.find((outcome) => outcome.refusal !== undefined)?.refusal;
    this.#lines.push(
      `keyrings paged ${JSON.stringify({ members, what, calls: outcomes.length, admitted, ranges, read, written, ...(judged ? { pass } : {}), ...(refusal === undefined ? {} : { refusal: refusal.split("\n")[0] }) })}`,
    );
  }

  async #pages(members: number): Promise<void> {
    const accounts = await this.#accounts(members);
    const owner = accounts?.[0];
    if (accounts === undefined || owner === undefined) return;
    const audience = new Ring();
    audience.signer = owner.signer;
    audience.anchor = { length: owner.ring.length, tip: owner.ring.tip };
    const device = Hex.encode(owner.signer.key);
    const chained = await audience.chain(
      {
        op: "root",
        name: { kind: "audience", table: "teams", row: `paged-${members}` },
        member: { kind: "account", key: Hex.decode(owner.ring.root) ?? ZERO },
      },
      ...accounts.slice(1).map((each) => account(each)),
    );
    const rooted: Outcome[] = [];
    for (let at = 0; at < chained.length; at += PAGE)
      rooted.push(
        await this.#append(owner.user, {
          ...(at === 0 ? {} : { root: audience.root }),
          entries: chained.slice(at, at + PAGE),
        }),
      );
    this.#phase(members, "root and Adds", rooted, true);
    const stage = () => ({ key: Hex.encode(audience.key ?? ZERO), device, entries: [] });
    const wraps = (from: number, to: number, filed: boolean) =>
      accounts.slice(from, to).map((each) => ({
        ...audience.wrap("account", each.ring.root, each.public),
        ...(filed ? { filed: true as const } : {}),
      }));
    const staged = async (entries: ArrayBuffer[], filed: boolean): Promise<Outcome[]> => {
      const pages = Math.ceil(accounts.length / PAGE);
      const outcomes: Outcome[] = [];
      for (let at = 0; at < pages; at += 1)
        outcomes.push(
          await this.#append(owner.user, {
            root: audience.root,
            entries: at === pages - 1 ? entries : [],
            wraps: wraps(at * PAGE, (at + 1) * PAGE, filed),
            stage: stage(),
          }),
        );
      return outcomes;
    };
    this.#phase(
      members,
      "first generation staged, Key beside its last page",
      await staged(await audience.chain(audience.rekey()), true),
      true,
    );
    this.#phase(
      members,
      "re-key staged, Key beside its last page",
      await staged(await audience.chain(audience.rekey()), false),
      true,
    );
    const next = audience.rekey();
    const first = await this.#append(owner.user, {
      root: audience.root,
      entries: [],
      wraps: wraps(0, PAGE, false),
      stage: stage(),
    });
    const whole = await this.#append(owner.user, {
      root: audience.root,
      entries: await audience.chain(next),
      wraps: wraps(PAGE, accounts.length, false),
      stage: stage(),
    });
    this.#phase(
      members,
      "re-key, a page staged, Key beside every other wrap",
      [first, whole],
      false,
    );
    const last = audience.rekey();
    const pages: Outcome[] = [];
    for (let at = 0; at < accounts.length - 1; at += PAGE)
      pages.push(
        await this.#append(owner.user, {
          root: audience.root,
          entries: [],
          wraps: wraps(at, Math.min(at + PAGE, accounts.length - 1), false),
          stage: stage(),
        }),
      );
    this.#phase(members, "re-key staged but for one member's wrap", pages, true);
    const { tip, length } = audience;
    const short = await this.#append(owner.user, {
      root: audience.root,
      entries: await audience.chain(last),
      stage: stage(),
    });
    audience.tip = tip;
    audience.length = length;
    this.#phase(members, "its Key without that wrap", [short], false);
    if (short.admitted || !String(short.refusal).includes("EMBEDDED_INVALID_ARGUMENT")) {
      this.#failed += 1;
      this.#lines.push(`keyrings paged a Key short of a wrap was not refused: ${short.refusal}`);
    }
    this.#phase(
      members,
      "its Key beside that wrap",
      [
        await this.#append(owner.user, {
          root: audience.root,
          entries: await audience.chain(last),
          wraps: wraps(accounts.length - 1, accounts.length, false),
          stage: stage(),
        }),
      ],
      true,
    );
  }

  async #walk(members: number): Promise<void> {
    const accounts = await this.#accounts(members);
    if (accounts === undefined) return;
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
          via: [],
          member: { kind: "recovery", key: recovery.key },
        }),
      }),
      true,
    );
    for (const [user, signer] of [
      [owner.user, owner.signer],
      [owner.user, dropped],
      [owner.user, keep],
      [forger.user, forger.signer],
    ] as const)
      this.#expect("a device lists its key", await this.#list(user, signer.key), true);
    await this.#listed("a device listed before the Reset", owner.user, dropped.key, true);
    const reset = [
      ...(await signed(
        recovery,
        { op: "reset", keep: keep.key, public: published() },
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
    await this.#listed("a device the Reset dismissed", owner.user, dropped.key, false);
    await this.#listed(
      "the root's device the Reset dismissed",
      owner.user,
      owner.signer.key,
      false,
    );
    await this.#listed("the device the Reset keeps", owner.user, keep.key, true);
    await this.#listed(
      "another principal's device past the Reset",
      forger.user,
      forger.signer.key,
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
    this.#expect(
      "the device added again lists its key",
      await this.#list(owner.user, dropped.key),
      true,
    );
    await this.#listed("the device added again", owner.user, dropped.key, true);
    this.#expect(
      "a Remove of that device",
      await this.#append(owner.user, {
        root: ring.root,
        entries: await signed(keep, { op: "remove", member: { kind: "device", key: dropped.key } }),
      }),
      true,
    );
    await this.#listed("the device its Remove removed", owner.user, dropped.key, false);
    await this.#listed("the Remove's signer", owner.user, keep.key, true);
    await this.#listed(
      "another principal's device past the Remove",
      forger.user,
      forger.signer.key,
      true,
    );
    this.#expect(
      "the removed device lists its key again",
      await this.#list(owner.user, dropped.key),
      false,
    );
  }
}

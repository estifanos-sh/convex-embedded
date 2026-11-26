import { execFileSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { env } from "node:process";

import { ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";

import { Hasher, Hex } from "../src/lib/digest";
import { Domain } from "../src/lib/domain";
import { LIMITS } from "../src/lib/limits";
import { record, text } from "../src/lib/record";
import { type Anchor, type Kind, type Member, type Op, writeEntry } from "../src/lib/sealed";
import { Writer } from "../src/lib/writer";
import { Calls } from "./linear/convex/calls";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type {
  Added,
  Appended,
  Attributed,
  Paged,
  Retained,
  Staged,
  Strict,
} from "../../../docs/spec/sync/keys.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const refreshSession = makeFunctionReference<"mutation">("accounts:refreshSession");
const append = makeFunctionReference<"mutation">("_embedded/keyrings:append");
const entries = makeFunctionReference<"query">("_embedded/keyrings:entries");
const wrap = makeFunctionReference<"query">("_embedded/keyrings:wrap");
const senders = makeFunctionReference<"query">("_embedded/keyrings:senders");
const recipients = makeFunctionReference<"query">("_embedded/keyrings:recipients");
const find = makeFunctionReference<"query">("_embedded/keyrings:find");

/** An audience past Convex's 8,192 array items, so no one call could carry its wraps ({@link Paged}). */
const AUDIENCE = 10_000;
/** The wraps, recipients or entries one page carries ({@link Paged}). */
const PAGE = LIMITS.indexRanges / 4;
/** Rotations after the removal: the wraps held after them are one a member, never one a rotation. */
const ROTATIONS = 10;
/** The lengths of the account logs a Reset's reads are counted at. */
const RESET_SHORT = 100;
const RESET_LONG = 1000;
/** The entries a padding append carries: past a few hundred it overruns a function's second. */
const PADDING = 100;
/** The ratio of a per-member cost at 10N over N past which an op is not linear in members. */
const LINEAR = 1.5;
const ZERO = new Uint8Array(32);
const SIGNATURE = 64;
/** What an entry's signature covers before its body: `SIGNED_ENTRY` of `crates/seal/src/log.rs`. */
const SIGNED_ENTRY = new TextEncoder().encode("convex-embedded/seal/signed-entry\0");
const ED25519 = { name: "Ed25519" } as const;
/** A wrap's and a sender record's layouts: HPKE's encapsulated key and sealed key, and a signer and signature beside one. */
const WRAPPED = 80;
const SENDER = 32 + 16 + WRAPPED + 64;

type Wrapped = {
  key: string;
  kind: Kind;
  member: string;
  recipient: ArrayBuffer;
  bytes: ArrayBuffer;
};
type Usage = {
  calls: number;
  /** The most queries one call's transaction made, as Convex counts them. */
  queries: number;
  read: number;
  written: number;
  readBytes: number;
  writtenBytes: number;
};

const random = (length: number): Uint8Array<ArrayBuffer> =>
  crypto.getRandomValues(new Uint8Array(length));
const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;

/** A device's Ed25519 key pair, which signs its entries as the deployment verifies them ({@link Strict}). */
class Signer {
  private constructor(
    readonly key: Uint8Array,
    private readonly secret: CryptoKey,
  ) {}

  static async open(): Promise<Signer> {
    const pair = await crypto.subtle.generateKey(ED25519, true, ["sign", "verify"]);
    const key = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    return new Signer(key, pair.privateKey);
  }

  /** `op` as an entry signed at `prev`, anchored at `anchor` when one is given. */
  async entry(prev: Uint8Array, op: Op, anchor?: Anchor): Promise<Uint8Array<ArrayBuffer>> {
    const out = new Writer();
    writeEntry(out, {
      body: { prev, signer: this.key, ...(anchor === undefined ? {} : { anchor }), op },
      signature: new Uint8Array(SIGNATURE),
    });
    const bytes = out.finish().slice();
    const body = bytes.subarray(0, bytes.length - SIGNATURE);
    const message = new Uint8Array(SIGNED_ENTRY.length + body.length);
    message.set(SIGNED_ENTRY);
    message.set(body, SIGNED_ENTRY.length);
    const signature = await crypto.subtle.sign(ED25519, this.secret, message);
    bytes.set(new Uint8Array(signature), bytes.length - SIGNATURE);
    return bytes;
  }
}

/**
 * A keyring as its member's device builds it: its root, its tip and the newest generation, its
 * entries signed by the device the deployment attributes them to ({@link Attributed}), a fresh
 * one apiece while none is named.
 */
class Ring {
  root = "";
  tip: Uint8Array = ZERO;
  length = 0;
  key: Uint8Array | undefined;
  /** The device that signs the entries chained next, a fresh one apiece while none is named. */
  signer: Signer | undefined;
  /** Where in its account's log an audience's entries are anchored ({@link Attributed}). */
  anchor: Anchor | undefined;

  /** `ops` as entries chained from the tip, which they advance. */
  async chain(...ops: Op[]): Promise<ArrayBuffer[]> {
    const chained: ArrayBuffer[] = [];
    for (const op of ops) {
      const signer = this.signer ?? (await Signer.open());
      const bytes = await signer.entry(this.tip, op, this.anchor);
      this.tip = new Hasher(Domain.SEAL_ENTRY).fixed(bytes).finish();
      if (this.length === 0) this.root = Hex.encode(this.tip);
      this.length += 1;
      chained.push(buffer(bytes));
    }
    return chained;
  }

  /** A new generation's `Key`, its `prev` linked past the first. */
  rekey(): Op {
    const first = this.key === undefined;
    this.key = random(16);
    return {
      op: "key",
      id: this.key,
      recipient: random(32),
      members: random(32),
      ...(first ? {} : { prev: { nonce: random(12), sealed: random(48) } }),
    };
  }

  /** The newest generation's wrap to `member`. */
  wrap(kind: Kind, member: string, recipient: Uint8Array): Wrapped {
    if (this.key === undefined) throw new Error("a wrap before the first key");
    return {
      key: Hex.encode(this.key),
      kind,
      member,
      recipient: buffer(recipient),
      bytes: buffer(random(WRAPPED)),
    };
  }
}

/**
 * A Convex Auth session's calls: each carries the token its fetcher answers, fetched again with
 * `forceRefreshToken` when the deployment answers the token expired, as Convex's client refetches
 * on an authentication error (`AuthenticationManager`), so a phase longer than a token's life
 * reaches its result.
 */
class Session {
  readonly #client: ConvexHttpClient;

  constructor(
    url: string,
    private readonly fetch: (args: { forceRefreshToken: boolean }) => Promise<string>,
  ) {
    this.#client = new ConvexHttpClient(url);
  }

  async open(): Promise<void> {
    this.#client.setAuth(await this.fetch({ forceRefreshToken: false }));
  }

  query(reference: FunctionReference<"query">, args: Record<string, unknown>): Promise<unknown> {
    return this.#call(() => this.#client.query(reference, args));
  }

  mutation(
    reference: FunctionReference<"mutation">,
    args: Record<string, unknown>,
  ): Promise<unknown> {
    return this.#call(() => this.#client.mutation(reference, args));
  }

  async #call(call: () => Promise<unknown>): Promise<unknown> {
    try {
      return await call();
    } catch (error) {
      if (!(error instanceof Error) || !/Token expired|Unauthenticated/.test(error.message))
        throw error;
      this.#client.setAuth(await this.fetch({ forceRefreshToken: true }));
      return await call();
    }
  }
}

/**
 * A member: its Convex Auth user and session, its device, and its account keyring's root and
 * newest public half.
 */
class Account {
  readonly ring = new Ring();
  readonly public = random(32);

  constructor(
    readonly client: Session,
    readonly user: string,
    readonly signer: Signer,
  ) {}

  get device(): Uint8Array {
    return this.signer.key;
  }

  get root(): string {
    return this.ring.root;
  }
}

/**
 * The `keyrings` product check ({@link Appended}, {@link Retained}): at N and 10N members, each a
 * Convex Auth user with its account keyring (a root, a first key and a wrap to its device), one
 * member creates an audience naming every other (a root, an `Add` each, a first key and a wrap a
 * member), adds one more, removes one (a `Remove`, a re-key and a wrap a remaining member) and
 * rotates {@link ROTATIONS} times. Each op's calls and the documents and bytes they read and wrote
 * come from the function log; the rows and layout bytes the deployment holds from `convex data`.
 * The wraps held after the rotations are one a member, an entry whose `prev` is not the head is
 * refused, a second device's `Add` of a member already added is answered and writes nothing
 * ({@link Added}), a removed member reads no wrap, any user reads an account's log, and each op's documents per
 * member at 10N stay within {@link LINEAR} of N's. A member's `Remove` of the joined member signed
 * by no device of its own leaves that member reading the entries and its wrap, so does its `Key`
 * signed so, which moves no current generation, and a `Reset` in an audience is refused
 * ({@link Attributed}).
 */
export class KeyringsCheck {
  constructor(private readonly setting: Setting) {}

  /**
   * {@link Paged}, {@link Staged}: an audience of {@link AUDIENCE} members, past what one call
   * carries, is rooted with its `Add`s {@link PAGE} a call and its first generation staged a page
   * of wraps at a time ahead of its `Key`, each marked filed, then rotated and has a member removed
   * so, every call within Convex's index ranges, and its recipients read back page by page, whole.
   * {@link PAGE} + 1 `Remove`s staged as a run leave the log's length as it was until their `Key`;
   * an `Add` ordered first moves the head past the run, which is staged again on the new head, and
   * the `Key` then lands with every `Remove` of it.
   * A staging survives an `Add` ordered before its `Key`, which then carries the joiner's wrap
   * alone; a page sent again as filed is answered and one that differs refused; a `Key` missing a
   * member's wrap, one whose staging a `Remove` tainted, and a page of a generation the log holds
   * are refused `EMBEDDED_INVALID_ARGUMENT`, writing nothing.
   */
  async paged(
    owner: Account,
    usage: (op: () => Promise<void>) => Promise<Usage>,
    run: string,
    failures: string[],
  ): Promise<Record<string, unknown>> {
    const ring = new Ring();
    ring.signer = owner.signer;
    ring.anchor = { length: owner.ring.length, tip: owner.ring.tip };
    const device = Hex.encode(owner.device);
    const fresh = () => ({ root: Hex.encode(random(32)), public: random(32) });
    const named = [
      { root: owner.root, public: owner.public },
      ...Array.from({ length: AUDIENCE - 1 }, fresh),
    ];
    type Named = (typeof named)[number];
    const member = (root: string): Member => ({ kind: "account", key: Hex.decode(root) ?? ZERO });
    const wrapped = (each: Named, filed = false) => ({
      ...ring.wrap("account", each.root, each.public),
      ...(filed ? { filed: true } : {}),
    });
    const call = (args: Record<string, unknown>) =>
      owner.client.mutation(append, {
        root: ring.root,
        entries: [],
        wraps: [],
        senders: [],
        ...args,
      });
    const stage = (removes: ArrayBuffer[] = []) => ({
      key: Hex.encode(ring.key ?? ZERO),
      device,
      entries: removes,
    });
    /** The newest key's wraps of `members`, `filed` marking their recipients, a page a call, the last beside `entries`. */
    const staged = async (entries: ArrayBuffer[], members: Named[], filed = false) => {
      const pages = Math.max(1, Math.ceil(members.length / PAGE));
      for (let at = 0; at < pages; at += 1)
        await call({
          entries: at === pages - 1 ? entries : [],
          wraps: members.slice(at * PAGE, (at + 1) * PAGE).map((each) => wrapped(each, filed)),
          stage: stage(),
        });
    };
    /** `removes` staged as a run of the newest key, a page a call ({@link Staged}). */
    const runs = async (removes: ArrayBuffer[]) => {
      for (let at = 0; at < removes.length; at += PAGE)
        await call({ stage: stage(removes.slice(at, at + PAGE)) });
    };
    const logLength = async (): Promise<number> =>
      Number(
        record(await owner.client.query(entries, { root: ring.root, from: 0, count: 1 }))?.length,
      );
    const refused = async (what: string, op: () => Promise<unknown>): Promise<void> => {
      const { tip, length } = ring;
      try {
        await op();
        failures.push(`${AUDIENCE}: ${what} was answered`);
      } catch (error) {
        if (!String(error).includes("EMBEDDED_INVALID_ARGUMENT"))
          failures.push(`${AUDIENCE}: ${what} failed otherwise: ${String(error)}`);
      }
      ring.tip = tip;
      ring.length = length;
    };
    const measured: Record<string, Usage> = {};
    try {
      measured.create = await usage(async () => {
        const chained = await ring.chain(
          {
            op: "root",
            name: { kind: "audience", table: "teams", row: `${run}-paged` },
            member: member(owner.root),
          },
          ...named.slice(1).map((each): Op => ({ op: "add", member: member(each.root) })),
        );
        await owner.client.mutation(append, {
          entries: chained.slice(0, PAGE),
          wraps: [],
          senders: [],
        });
        for (let at = PAGE; at < chained.length; at += PAGE)
          await call({ entries: chained.slice(at, at + PAGE) });
        await staged(await ring.chain(ring.rekey()), named, true);
      });
      measured.recipients = await usage(async () => {
        let after = "";
        let read = 0;
        for (;;) {
          const page = record(
            await owner.client.query(recipients, {
              root: ring.root,
              key: Hex.encode(ring.key ?? ZERO),
              after,
              count: PAGE,
            }),
          );
          const rows: unknown[] = Array.isArray(page?.recipients) ? page.recipients : [];
          read += rows.length;
          after = text(record(rows.at(-1))?.member) ?? after;
          if (page?.done === true || rows.length === 0) break;
        }
        if (read !== AUDIENCE)
          failures.push(`${AUDIENCE}: the first generation's recipients read ${read}, not all`);
      });
      measured.rotate = await usage(async () => {
        await staged(await ring.chain(ring.rekey()), named);
      });
      const gone = named.pop();
      measured.remove = await usage(async () => {
        await staged(
          await ring.chain({ op: "remove", member: member(gone?.root ?? "") }, ring.rekey()),
          named,
        );
      });

      const leaving = named.splice(-(PAGE + 1));
      const removes = (): Promise<ArrayBuffer[]> =>
        ring.chain(...leaving.map((each): Op => ({ op: "remove", member: member(each.root) })));
      const removal = ring.rekey();
      measured.removes = await usage(async () => {
        const { tip, length: before } = ring;
        await runs(await removes());
        const held = await logLength();
        if (held !== before)
          failures.push(
            `${AUDIENCE}: a staged run of Removes moved the log to ${held} of ${before}`,
          );
        ring.tip = tip;
        ring.length = before;
        const joined = fresh();
        await call({
          entries: await ring.chain({
            op: "add",
            member: member(joined.root),
            recipient: joined.public,
          }),
        });
        await runs(await removes());
        await staged(await ring.chain(removal), [...named, joined], true);
        named.push(joined);
      });
      const removed = await logLength();
      if (removed !== ring.length)
        failures.push(
          `${AUDIENCE}: ${PAGE + 1} staged Removes and their Key left the log ${removed} long, not ${ring.length}`,
        );

      const raced = ring.rekey();
      const ahead = named.slice();
      measured.race = await usage(async () => {
        await staged([], ahead);
        const joined = fresh();
        await call({
          entries: await ring.chain({
            op: "add",
            member: member(joined.root),
            recipient: joined.public,
          }),
        });
        named.push(joined);
        await call({
          entries: await ring.chain(raced),
          wraps: [wrapped(joined, true)],
          stage: stage(),
        });
      });
      const logged = Hex.encode(ring.key ?? ZERO);

      const next = ring.rekey();
      const first = named.slice(0, PAGE).map((each) => wrapped(each));
      await call({ wraps: first, stage: stage() });
      measured.resent = await usage(async () => {
        await call({ wraps: first, stage: stage() });
      });
      const [one] = first;
      if (one !== undefined)
        await refused("a staged wrap sent again with other bytes", () =>
          call({ wraps: [{ ...one, bytes: buffer(random(WRAPPED)) }], stage: stage() }),
        );
      await refused("a Key whose staging lacks a member's wrap", async () =>
        call({
          entries: await ring.chain(next),
          wraps: named.slice(PAGE, -1).map((each) => wrapped(each)),
          stage: stage(),
        }),
      );
      await call({
        entries: await ring.chain(next),
        wraps: named.slice(PAGE).map((each) => wrapped(each)),
        stage: stage(),
      });

      const tainted = ring.rekey();
      await staged([], named);
      const taint = named.pop();
      await call({
        entries: await ring.chain({ op: "remove", member: member(taint?.root ?? "") }),
      });
      await refused("a Key whose staging a Remove tainted", async () =>
        call({ entries: await ring.chain(tainted), stage: stage() }),
      );
      await refused("a staging of a generation the log holds", () =>
        call({ wraps: [], stage: { key: logged, device, entries: [] } }),
      );
      Object.assign(measured, await this.unattributed(owner, usage, run, failures));
      Object.assign(measured, await this.edges(owner, usage, run, failures));
    } catch (error) {
      failures.push(`${AUDIENCE}: a paged audience failed: ${String(error)}`);
      return measured;
    }
    for (const [name, each] of Object.entries(measured))
      if (each.queries > LIMITS.indexRanges)
        failures.push(
          `${AUDIENCE}: ${name} made ${each.queries} queries, past ${LIMITS.indexRanges}`,
        );
    return measured;
  }

  /**
   * {@link Attributed}: a device no member's account holds appends {@link PAGE} `Add`s, refused
   * whole, so none counts toward the members a `Key` stages a wrap of: the owner's `Key` wrapping
   * only itself is taken, and so is an `Add` after it.
   */
  async unattributed(
    owner: Account,
    usage: (op: () => Promise<void>) => Promise<Usage>,
    run: string,
    failures: string[],
  ): Promise<Record<string, Usage>> {
    const ring = new Ring();
    ring.anchor = { length: owner.ring.length, tip: owner.ring.tip };
    const strangers = Array.from({ length: PAGE }, () => ({
      root: Hex.encode(random(32)),
      public: random(32),
    }));
    const add = (each: { root: string }): Op => ({
      op: "add",
      member: { kind: "account", key: Hex.decode(each.root) ?? ZERO },
      recipient: random(32),
    });
    const send = (entries: ArrayBuffer[], wraps: Wrapped[], root = ring.root) =>
      owner.client.mutation(append, {
        ...(root === "" ? {} : { root }),
        entries,
        wraps,
        senders: [],
      });
    const measured: Record<string, Usage> = {};
    try {
      ring.signer = owner.signer;
      const rooted = await ring.chain({
        op: "root",
        name: { kind: "audience", table: "teams", row: `${run}-stranger` },
        member: { kind: "account", key: Hex.decode(owner.root) ?? ZERO },
      });
      rooted.push(...(await ring.chain(ring.rekey())));
      await send(rooted, [ring.wrap("account", owner.root, owner.public)], "");
      ring.signer = await Signer.open();
      const { tip, length } = ring;
      measured.strangers = await usage(async () => {
        try {
          await send(await ring.chain(...strangers.map(add)), []);
          failures.push(`${PAGE}: Adds signed by no device of a member were answered`);
        } catch (error) {
          if (!String(error).includes("EMBEDDED_INVALID_ARGUMENT"))
            failures.push(`${PAGE}: unattributed Adds failed otherwise: ${String(error)}`);
        }
      });
      ring.tip = tip;
      ring.length = length;
      ring.signer = owner.signer;
      measured.keyed = await usage(async () => {
        await send(await ring.chain(ring.rekey()), [
          ring.wrap("account", owner.root, owner.public),
        ]);
      });
      await send(await ring.chain(add({ root: Hex.encode(random(32)) })), []);
    } catch (error) {
      failures.push(`${PAGE}: unattributed Adds failed: ${String(error)}`);
    }
    return measured;
  }

  /**
   * {@link Staged}: a device the component must not trust forms two calls the honest sealer never
   * sends. A `Remove` of a member and an unattributed `Add` of it in one call is refused whole,
   * leaving the member named, so a `Key` wrapping every member but it is refused; and an
   * audience's `Remove`s of {@link PAGE} members, with no `Key` in the call, fit Convex's index
   * ranges, each member one indexed read.
   */
  async edges(
    owner: Account,
    usage: (op: () => Promise<void>) => Promise<Usage>,
    run: string,
    failures: string[],
  ): Promise<Record<string, Usage>> {
    const measured: Record<string, Usage> = {};
    const account = (root: string): Member => ({
      kind: "account",
      key: Hex.decode(root) ?? ZERO,
    });
    const open = async (ring: Ring, row: string, members: string[]) => {
      ring.signer = owner.signer;
      ring.anchor = { length: owner.ring.length, tip: owner.ring.tip };
      const chained = await ring.chain(
        {
          op: "root",
          name: { kind: "audience", table: "teams", row: `${run}-${row}` },
          member: account(owner.root),
        },
        ...members.map((root): Op => ({
          op: "add",
          member: account(root),
          recipient: random(32),
        })),
      );
      chained.push(...(await ring.chain(ring.rekey())));
      await owner.client.mutation(append, {
        entries: chained,
        wraps: [owner.root, ...members].map((root) => ring.wrap("account", root, random(32))),
        senders: [],
      });
    };
    const send = (ring: Ring, entries: ArrayBuffer[], wraps: Wrapped[] = []) =>
      owner.client.mutation(append, { root: ring.root, entries, wraps, senders: [] });
    try {
      const ghost = new Ring();
      const member = Hex.encode(random(32));
      await open(ghost, "ghost", [member]);
      measured.ghost = await usage(async () => {
        const { tip, length } = ghost;
        ghost.signer = owner.signer;
        const chained = await ghost.chain({ op: "remove", member: account(member) });
        ghost.signer = await Signer.open();
        chained.push(
          ...(await ghost.chain({ op: "add", member: account(member), recipient: random(32) })),
        );
        try {
          await send(ghost, chained);
          failures.push("a Remove and an Add no member's device signs, in one call, were answered");
        } catch (error) {
          if (!String(error).includes("EMBEDDED_INVALID_ARGUMENT"))
            failures.push(`the ghost's unattributed Add failed otherwise: ${String(error)}`);
        }
        ghost.tip = tip;
        ghost.length = length;
        ghost.signer = owner.signer;
        try {
          await send(ghost, await ghost.chain(ghost.rekey()), [
            ghost.wrap("account", owner.root, owner.public),
          ]);
          failures.push("a member removed and added again by another device was not counted");
        } catch (error) {
          if (!String(error).includes("EMBEDDED_INVALID_ARGUMENT"))
            failures.push(`the ghost's short Key failed otherwise: ${String(error)}`);
        }
        ghost.tip = tip;
        ghost.length = length;
      });
    } catch (error) {
      failures.push(`the ghost member call failed: ${String(error)}`);
    }
    try {
      const ring = new Ring();
      const members = Array.from({ length: PAGE }, () => Hex.encode(random(32)));
      await open(ring, "keyless", members);
      measured.keyless = await usage(async () => {
        ring.signer = owner.signer;
        await send(
          ring,
          await ring.chain(...members.map((root): Op => ({ op: "remove", member: account(root) }))),
        );
      });
    } catch (error) {
      failures.push(`${PAGE}: removing members with no Key failed: ${String(error)}`);
    }
    return measured;
  }

  async run(): Promise<void> {
    const { url, scale, out } = this.setting;
    const verdict = new Verdict(out, scale, "keyrings");
    verdict.watch();
    if (out === undefined)
      verdict.fail("the keyrings check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const measured: Record<string, unknown>[] = [];
    const perMember: Array<Record<string, number>> = [];
    const queries: Array<Record<string, number>> = [];
    let last: { owner: Account; usage: (op: () => Promise<void>) => Promise<Usage> } | undefined;

    for (const members of [scale, 10 * scale]) {
      const accounts: Account[] = [];
      for (let index = 0; index <= members; index += 1) {
        const answer: unknown = await hosted.mutation(signUp, {
          username: `keyrings-${run}-${members}-${index}`,
          password: `keyrings-${run}-password`,
        });
        const tokens = record(record(answer)?.tokens);
        const failed = () => verdict.fail(`a sign-up answered ${JSON.stringify(answer)}`);
        let access = text(tokens?.accessToken) ?? failed();
        let refresh = text(tokens?.refreshToken) ?? failed();
        const user = text(tokens?.userId) ?? failed();
        const client = new Session(url, async ({ forceRefreshToken }) => {
          if (!forceRefreshToken) return access;
          const rotated = record(
            record(await hosted.mutation(refreshSession, { refreshToken: refresh }))?.tokens,
          );
          access = text(rotated?.accessToken) ?? verdict.fail("refreshSession rotated no token");
          refresh = text(rotated?.refreshToken) ?? verdict.fail("refreshSession rotated no token");
          return access;
        });
        await client.open();
        accounts.push(new Account(client, user, await Signer.open()));
      }
      const few = () => verdict.fail("too few members");
      const [first, second, ...rest] = accounts;
      const owner = first ?? few();
      const removed = second ?? few();
      const joining = accounts.at(-1) ?? few();

      const usage = async (op: () => Promise<void>): Promise<Usage> => {
        const since = await marks.fence(hosted);
        await op();
        const until = await marks.fence(hosted);
        return KeyringsCheck.used(marks, since, until);
      };

      const account = await usage(async () => {
        for (const each of accounts) {
          const { device, ring } = each;
          ring.signer = each.signer;
          const chained = await ring.chain(
            {
              op: "root",
              name: { kind: "account", user: each.user },
              member: { kind: "device", key: device },
            },
            ring.rekey(),
          );
          await each.client.mutation(append, {
            entries: chained,
            wraps: [ring.wrap("device", Hex.encode(device), random(32))],
            senders: [],
          });
        }
      });

      const audience = new Ring();
      audience.signer = owner.signer;
      audience.anchor = { length: owner.ring.length, tip: owner.ring.tip };
      const named = accounts.slice(0, -1);
      const create = await usage(async () => {
        const ops: Op[] = [
          {
            op: "root",
            name: { kind: "audience", table: "teams", row: `${run}-${members}` },
            member: { kind: "account", key: Hex.decode(owner.root) ?? ZERO },
          },
          ...named.slice(1).map((each): Op => ({
            op: "add",
            member: { kind: "account", key: Hex.decode(each.root) ?? ZERO },
          })),
        ];
        const chained = await audience.chain(...ops);
        chained.push(...(await audience.chain(audience.rekey())));
        await owner.client.mutation(append, {
          entries: chained,
          wraps: named.map((each) => audience.wrap("account", each.root, each.public)),
          senders: [],
        });
      });

      const drawn = { key: Hex.encode(audience.key ?? ZERO), sender: Hex.encode(random(16)) };
      const sender = await usage(async () => {
        await removed.client.mutation(append, {
          root: audience.root,
          entries: [],
          wraps: [],
          senders: [{ ...drawn, bytes: buffer(random(SENDER)) }],
        });
      });

      const stale = audience.tip;
      const add = await usage(async () => {
        await owner.client.mutation(append, {
          root: audience.root,
          entries: await audience.chain({
            op: "add",
            member: { kind: "account", key: Hex.decode(joining.root) ?? ZERO },
            recipient: joining.public,
          }),
          wraps: [audience.wrap("account", joining.root, joining.public)],
          senders: [],
        });
      });

      const heldLength = async (): Promise<number> =>
        Number(
          record(await owner.client.query(entries, { root: audience.root, from: 0, count: 1 }))
            ?.length,
        );
      const before = await heldLength();
      let duplicate: Usage | undefined;
      try {
        duplicate = await usage(async () => {
          await removed.client.mutation(append, {
            root: audience.root,
            entries: [
              await KeyringsCheck.entry(stale, {
                op: "add",
                member: { kind: "account", key: Hex.decode(joining.root) ?? ZERO },
                recipient: joining.public,
              }),
            ],
            wraps: [audience.wrap("account", joining.root, joining.public)],
            senders: [],
          });
        });
      } catch (error) {
        failures.push(
          `${members}: a second device's Add of an added member was refused: ${String(error)}`,
        );
      }
      const after = await heldLength();
      if (after !== before)
        failures.push(`${members}: a duplicate Add left ${after} entries, not ${before}`);

      const refused = async (what: string, call: () => Promise<unknown>): Promise<void> => {
        try {
          await call();
          failures.push(`${members}: ${what} was answered`);
        } catch (error) {
          if (!String(error).includes("EMBEDDED_INVALID_ARGUMENT"))
            failures.push(`${members}: ${what} failed otherwise: ${String(error)}`);
        }
      };
      const forger = rest[0] ?? few();
      const forged = await usage(async () => {
        const { tip, length } = audience;
        audience.signer = await Signer.open();
        const chained = await audience.chain({
          op: "remove",
          member: { kind: "account", key: Hex.decode(joining.root) ?? ZERO },
        });
        audience.signer = owner.signer;
        audience.tip = tip;
        audience.length = length;
        await refused("a member's Remove signed by no device of its own", () =>
          forger.client.mutation(append, {
            root: audience.root,
            entries: chained,
            wraps: [],
            senders: [],
          }),
        );
      });
      const unchanged = await KeyringsCheck.joined(joining, audience);
      console.log(`check keyrings: ${members}: after a forged Remove ${JSON.stringify(unchanged)}`);
      if (!unchanged.reads || !unchanged.wrapped)
        failures.push(
          `${members}: a member's Remove of another signed by no device of its own moved it: ${JSON.stringify(unchanged)}`,
        );
      const keyed = audience.key;
      const forgedKey = await usage(async () => {
        const { tip, length } = audience;
        audience.signer = await Signer.open();
        const chained = await audience.chain(audience.rekey());
        audience.signer = owner.signer;
        audience.key = keyed;
        audience.tip = tip;
        audience.length = length;
        await refused("a member's Key signed by no device of its own", () =>
          forger.client.mutation(append, {
            root: audience.root,
            entries: chained,
            wraps: [],
            senders: [],
          }),
        );
      });
      const rekeyed = await KeyringsCheck.joined(joining, audience);
      console.log(`check keyrings: ${members}: after a forged Key ${JSON.stringify(rekeyed)}`);
      if (!rekeyed.reads || !rekeyed.wrapped)
        failures.push(
          `${members}: a member's Key signed by no device of its own moved the current generation: ${JSON.stringify(rekeyed)}`,
        );

      const remaining = [owner, ...rest];
      const remove = await usage(async () => {
        const chained = await audience.chain({
          op: "remove",
          member: { kind: "account", key: Hex.decode(removed.root) ?? ZERO },
        });
        chained.push(...(await audience.chain(audience.rekey())));
        await owner.client.mutation(append, {
          root: audience.root,
          entries: chained,
          wraps: remaining.map((each) => audience.wrap("account", each.root, each.public)),
          senders: [],
        });
      });

      const rotate = await usage(async () => {
        for (let round = 0; round < ROTATIONS; round += 1)
          await owner.client.mutation(append, {
            root: audience.root,
            entries: await audience.chain(audience.rekey()),
            wraps: remaining.map((each) => audience.wrap("account", each.root, each.public)),
            senders: [],
          });
      });

      if (members === scale) {
        const grown: Array<Record<string, number>> = [];
        for (const [each, length] of [
          [joining, RESET_SHORT],
          [removed, RESET_LONG],
        ] as const) {
          const ring = each.ring;
          const dropped = (await Signer.open()).key;
          const signer = await Signer.open();
          const keep = await Signer.open();
          const pad = (count: number): Op[] =>
            Array.from({ length: count }, () => ({ op: "pin", root: random(32) }));
          for (let left = length - ring.length - 3; left > 0; left -= PADDING)
            await each.client.mutation(append, {
              root: ring.root,
              entries: await ring.chain(...pad(Math.min(left, PADDING))),
              wraps: [],
              senders: [],
            });
          await each.client.mutation(append, {
            root: ring.root,
            entries: await ring.chain(
              { op: "add", member: { kind: "device", key: dropped } },
              { op: "add", member: { kind: "recovery", key: signer.key } },
            ),
            wraps: [],
            senders: [],
          });
          const before = ring.length;
          ring.signer = signer;
          const resetting = await ring.chain(
            { op: "reset", keep: keep.key },
            { op: "remove", member: { kind: "recovery", key: signer.key } },
          );
          ring.signer = keep;
          const reset = await usage(async () => {
            await each.client.mutation(append, {
              root: ring.root,
              entries: resetting,
              wraps: [],
              senders: [],
            });
          });
          const rejoin = await usage(async () => {
            await each.client.mutation(append, {
              root: ring.root,
              entries: await ring.chain({ op: "add", member: { kind: "device", key: dropped } }),
              wraps: [],
              senders: [],
            });
          });
          const held = Number(
            record(await each.client.query(entries, { root: ring.root, from: 0, count: 1 }))
              ?.length,
          );
          if (held !== before + 3)
            failures.push(
              `${members}: after a Reset a dropped device's Add left ${held - before - 2} entries, not 1`,
            );
          grown.push({ length, resetRead: reset.read, rejoinRead: rejoin.read });
        }
        const [short, long] = grown;
        if (short !== undefined && long !== undefined && long.resetRead > short.resetRead)
          failures.push(
            `a Reset reads ${long.resetRead} documents at ${long.length} entries and ${short.resetRead} at ${short.length}: it reads the log`,
          );
        measured.push({ reset: grown });

        const ring = owner.ring;
        const [dropped, rec, keep, mid, later, last] = await Promise.all(
          Array.from({ length: 6 }, () => Signer.open()),
        );
        const device = (signer: Signer | undefined): Op => ({
          op: "add",
          member: { kind: "device", key: signer?.key ?? ZERO },
        });
        const send = async (chained: ArrayBuffer[], wraps: Wrapped[] = []): Promise<void> => {
          await owner.client.mutation(append, {
            root: ring.root,
            entries: chained,
            wraps,
            senders: [],
          });
        };
        const joinedAs = async (member: Signer | undefined): Promise<string | undefined> =>
          text(
            record(
              await owner.client.query(wrap, {
                root: ring.root,
                member: Hex.encode(member?.key ?? ZERO),
              }),
            )?.key,
          );
        const signedBy = async (
          signer: Signer | undefined,
          ...ops: Op[]
        ): Promise<ArrayBuffer[]> => {
          ring.signer = signer;
          return await ring.chain(...ops);
        };
        await send(await signedBy(owner.signer, device(dropped), device(rec)));
        const call = [
          ...(await signedBy(
            rec,
            { op: "reset", keep: keep?.key ?? ZERO },
            device(mid),
            { op: "remove", member: { kind: "device", key: mid?.key ?? ZERO } },
            device(mid),
          )),
          ...(await signedBy(keep, device(later))),
          ...(await signedBy(owner.signer, device(last))),
        ];
        await send(call);
        const gave = ring.rekey();
        await send(await signedBy(mid, gave), [
          ring.wrap("device", Hex.encode(mid?.key ?? ZERO), random(32)),
        ]);
        const first = ring.key === undefined ? undefined : Hex.encode(ring.key);
        const ignored = [];
        for (const signer of [dropped, last]) ignored.push(await signedBy(signer, ring.rekey()));
        ring.key = first === undefined ? undefined : Hex.decode(first);
        for (const chained of ignored) await send(chained);
        const held = await joinedAs(mid);
        if (first === undefined || held !== first)
          failures.push(
            `${members}: a Reset, a Remove and an Add of one device in one call left it ${held === undefined ? "holding no wrap" : "not the signer of the generation it keyed"}, or a device the Reset dismissed or an Add signed by one keyed a generation: ${held ?? "no wrap"} for ${first ?? "none"}`,
          );
        await send(await signedBy(later, ring.rekey()), [
          ring.wrap("device", Hex.encode(later?.key ?? ZERO), random(32)),
        ]);
        const lastKey = ring.key === undefined ? undefined : Hex.encode(ring.key);
        if ((await joinedAs(later)) !== lastKey)
          failures.push(`${members}: a device added after a Reset in its call keyed no generation`);
        ring.signer = owner.signer;
      }

      await refused("an entry whose prev is not the head", async () =>
        owner.client.mutation(append, {
          root: audience.root,
          entries: [
            await KeyringsCheck.entry(stale, {
              op: "remove",
              member: { kind: "account", key: Hex.decode(owner.root) ?? ZERO },
            }),
          ],
          wraps: [],
          senders: [],
        }),
      );
      await refused("a removed member's wrap", () =>
        removed.client.query(wrap, { root: audience.root, member: removed.root }),
      );
      try {
        await owner.client.query(entries, { root: removed.root, from: 0, count: 10 });
      } catch (error) {
        failures.push(
          `${members}: another user's account log, a directory, was refused: ${String(error)}`,
        );
      }

      const read = await usage(async () => {
        const answer: unknown = await joining.client.query(entries, {
          root: audience.root,
          from: 0,
          count: audience.length,
        });
        const listed = record(answer)?.entries;
        if (!Array.isArray(listed) || listed.length !== audience.length)
          failures.push(
            `${members}: the joined member read ${JSON.stringify(record(answer)?.length)} entries of ${audience.length}`,
          );
        const own: unknown = await joining.client.query(wrap, {
          root: audience.root,
          member: joining.root,
        });
        if (audience.key === undefined || text(record(own)?.key) !== Hex.encode(audience.key))
          failures.push(`${members}: the joined member's wrap is not of the newest key`);
        const roots: unknown = await joining.client.query(find, {
          name: { table: "teams", row: `${run}-${members}` },
        });
        if (!Array.isArray(roots) || roots[0] !== audience.root)
          failures.push(`${members}: find answered ${JSON.stringify(roots)}`);
        await joining.client.query(entries, {
          root: owner.root,
          from: 0,
          count: 10,
          via: audience.root,
        });
      });
      const records: unknown = await joining.client.query(senders, {
        root: audience.root,
        key: drawn.key,
        after: "",
        count: 2,
      });
      if (
        !Array.isArray(records) ||
        records.length !== 1 ||
        text(record(records[0])?.sender) !== drawn.sender
      )
        failures.push(
          `${members}: the first generation's sender records read ${JSON.stringify(records)}`,
        );

      const held = KeyringsCheck.held(
        audience.root,
        accounts.map((each) => each.root),
      );
      const wraps = held.audience.wraps;
      if (wraps !== remaining.length)
        failures.push(
          `${members}: the audience holds ${wraps} wraps after ${ROTATIONS} rotations, not one each of ${remaining.length} members`,
        );
      const ops = {
        account,
        create,
        sender,
        add,
        duplicate,
        forged,
        forgedKey,
        remove,
        rotate,
        read,
      };
      measured.push({ members, ops, held, entries: audience.length, unchanged });
      last = { owner, usage };
      queries.push({
        create: create.queries,
        remove: remove.queries - (remaining.length + 1),
        rotate: rotate.queries - remaining.length,
      });
      // Last, since a deployment that admits it dismisses every member.
      await refused("a `Reset` in an audience", async () =>
        forger.client.mutation(append, {
          root: audience.root,
          entries: [
            await KeyringsCheck.entry(
              audience.tip,
              { op: "reset", keep: forger.device },
              forger.signer,
            ),
          ],
          wraps: [],
          senders: [],
        }),
      );
      perMember.push({
        accountRead: account.read / accounts.length,
        accountWritten: account.written / accounts.length,
        createRead: create.read / named.length,
        createWritten: create.written / named.length,
        removeWritten: remove.written / remaining.length,
        rotateWritten: rotate.written / ROTATIONS / remaining.length,
        addWritten: add.written,
        addRead: add.read,
        heldWraps: wraps / remaining.length,
      });
    }

    const [small, large] = perMember;
    const ratios: Record<string, number> = {};
    if (small !== undefined && large !== undefined)
      for (const [name, value] of Object.entries(large)) {
        const ratio = value / (small[name] ?? 1);
        ratios[name] = ratio;
        if (!(ratio <= LINEAR))
          failures.push(`${name} at 10N is ${ratio.toFixed(2)}x N's, past ${LINEAR}x: not linear`);
      }
    const [fewer, more] = queries;
    if (fewer !== undefined && more !== undefined) {
      if (!((more.create ?? 0) <= LINEAR * (fewer.create ?? 0)))
        failures.push(
          `create makes ${fewer.create} queries at ${scale} members and ${more.create} at ${10 * scale}: its queries grow with the audience`,
        );
      for (const name of ["remove", "rotate"])
        if (!((more[name] ?? 0) <= (fewer[name] ?? 0)))
          failures.push(
            `${name} makes ${fewer[name]} queries beyond one a member at ${scale} members and ${more[name]} at ${10 * scale}: its other queries grow with the audience`,
          );
    }
    if (last !== undefined)
      measured.push({ paged: await this.paged(last.owner, last.usage, run, failures) });
    marks.close();
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "keyrings",
      phase: "once",
      ops: 0,
      ms: 0,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      runs: measured,
      perMember,
      ratios,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check keyrings: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check keyrings: ${failure}`);
    const written = `${out}.backend.${scale}.keyrings.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** An entry at `prev`, apart from any ring, signed by `signer` or a fresh device. */
  static async entry(this: void, prev: Uint8Array, op: Op, signer?: Signer): Promise<ArrayBuffer> {
    return buffer(await (signer ?? (await Signer.open())).entry(prev, op));
  }

  /**
   * {@link Attributed}: whether `member` still reads `audience`'s entries, which only a joined
   * member does, and its own wrap of the newest generation.
   */
  static async joined(
    this: void,
    member: Account,
    audience: Ring,
  ): Promise<{ reads: boolean; wrapped: boolean }> {
    const reads = await member.client
      .query(entries, { root: audience.root, from: 0, count: 1 })
      .then(
        () => true,
        () => false,
      );
    const own = await member.client
      .query(wrap, { root: audience.root, member: member.root })
      .catch(() => null);
    return {
      reads,
      wrapped: audience.key !== undefined && text(record(own)?.key) === Hex.encode(audience.key),
    };
  }

  /**
   * The `_embedded/keyrings` calls the log completed from `since` to `until` and the documents and
   * bytes they read and wrote: the log reports a component call's usage within its caller's.
   */
  static used(this: void, marks: Marks, since: number, until: number): Usage {
    const used: Usage = {
      calls: 0,
      queries: 0,
      read: 0,
      written: 0,
      readBytes: 0,
      writtenBytes: 0,
    };
    for (const event of marks.lines(since)) {
      if (Number(event.timestamp) >= until) continue;
      if (!String(event.identifier).startsWith("_embedded/keyrings")) continue;
      const stats = record(event.usageStats) ?? {};
      used.calls += 1;
      for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
        const messages = record(line)?.messages;
        const parts = Array.isArray(messages)
          ? messages.map((part) => String(part).replace(/^'|'$/g, ""))
          : [];
        if (parts[0] === Calls.MARK && parts[2]?.endsWith("keyrings/append"))
          used.queries = Math.max(used.queries, Number(parts[7]));
      }
      used.read += Number(stats.databaseReadDocuments ?? 0);
      used.written += Number(stats.databaseWriteDocuments ?? 0);
      used.readBytes += Number(stats.databaseReadBytes ?? 0);
      used.writtenBytes += Number(stats.databaseWriteBytes ?? 0);
    }
    return used;
  }

  /**
   * What the deployment holds of the audience `root` and the accounts `accounts`, from `convex
   * data`: rows a table, and the layout bytes of entries, wraps, sender records and recipients.
   */
  static held(
    this: void,
    root: string,
    accounts: readonly string[],
  ): Record<"audience" | "accounts", Record<string, number>> {
    const convex = env.EMBEDDED_BENCH_CONVEX;
    const project = env.EMBEDDED_BENCH_PROJECT;
    if (convex === undefined || project === undefined)
      throw new Error(
        "the keyrings check reads the deployment's tables through EMBEDDED_BENCH_CONVEX",
      );
    const table = (name: string): Record<string, unknown>[] =>
      execFileSync(
        convex,
        ["data", name, "--component", "embedded", "--limit", "10000", "--format", "jsonl"],
        { cwd: project, encoding: "utf8", maxBuffer: 1 << 30 },
      )
        .split("\n")
        .flatMap((line) => {
          const parsed =
            line.trim() === ""
              ? undefined
              : record(JSON.parse(line.replaceAll(/Bytes\("([^"]*)"\)/g, '{"$$bytes":"$1"}')));
          return parsed === undefined ? [] : [parsed];
        });
    const length = (value: unknown): number => {
      const encoded = text(record(value)?.$bytes);
      return encoded === undefined ? 0 : Buffer.from(encoded, "base64").length;
    };
    const rings = new Map<string, string>();
    for (const head of table("keyrings")) {
      const id = text(head._id);
      const named = text(head.root);
      if (id !== undefined && named !== undefined) rings.set(id, named);
    }
    const accounted = new Set(accounts);
    const empty = () => ({
      keyrings: 0,
      entries: 0,
      wraps: 0,
      senders: 0,
      recipients: 0,
      bytes: 0,
    });
    const held = { audience: empty(), accounts: empty() };
    const into = (keyring: unknown) => {
      const named = rings.get(text(keyring) ?? "");
      return named === root
        ? held.audience
        : named !== undefined && accounted.has(named)
          ? held.accounts
          : undefined;
    };
    for (const name of [root, ...accounts]) {
      const at = name === root ? held.audience : held.accounts;
      if ([...rings.values()].includes(name)) at.keyrings += 1;
    }
    for (const row of table("entries")) {
      const at = into(row.keyring);
      if (at === undefined) continue;
      const recipients = Array.isArray(row.recipients) ? row.recipients.length : 0;
      at.entries += 1;
      at.recipients += recipients;
      at.bytes += length(row.bytes) + recipients * 65;
    }
    for (const kind of ["wraps", "senders"] as const)
      for (const row of table(kind)) {
        const at = into(row.keyring);
        if (at === undefined) continue;
        at[kind] += 1;
        at.bytes += length(row.bytes);
      }
    return held;
  }
}

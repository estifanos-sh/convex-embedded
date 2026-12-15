import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Hex } from "../src/lib/digest";
import { Reader } from "../src/lib/reader";
import { record, text } from "../src/lib/record";
import { readEntry } from "../src/lib/sealed";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import { Recorded } from "./recorded";
import { Stopper } from "./stopper";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type {
  Call,
  Delivered,
  File,
  Opened,
  Unkeyed,
  Recorded as Traced,
  Served,
  Stated,
} from "../../../docs/spec/fields/sealed.yaml";
import type { Added, Held, Trusted, Unlock, Unlocked } from "../../../docs/spec/sync/keys.yaml";
import type { Projected } from "../../../docs/spec/runtime/schema.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const signIn = makeFunctionReference<"mutation">("accounts:signInWithUsernamePassword");
const keysState = makeFunctionReference<"query">("_embedded/keys:state");
const keysUnlock = makeFunctionReference<"mutation">("_embedded/keys:unlock");
const refresh = makeFunctionReference<"mutation">("accounts:refreshSession");
const create = makeFunctionReference<"mutation">("vaults:create");
const add = makeFunctionReference<"mutation">("vaults:add");
const addAfterRead = makeFunctionReference<"mutation">("vaults:addAfterRead");
const remove = makeFunctionReference<"mutation">("vaults:remove");
const touch = makeFunctionReference<"mutation">("vaults:touch");
const forge = makeFunctionReference<"mutation">("vaults:forge");
const forgeAround = makeFunctionReference<"mutation">("plain:forge");
const bare = makeFunctionReference<"mutation">("plain:vault");
const relay = makeFunctionReference<"action">("local/vaults:relay");
const write = makeFunctionReference<"mutation">("vaults:write");
const ledger = makeFunctionReference<"mutation">("vaults:ledger");
const roster = makeFunctionReference<"query">("vaults:members");
const list = makeFunctionReference<"query">("vaults:list");
const named = makeFunctionReference<"query">("vaults:named");
const vaultOf = makeFunctionReference<"query">("vaults:vault");
const find = makeFunctionReference<"query">("_embedded/keyrings:find");
const entriesOf = makeFunctionReference<"query">("_embedded/keyrings:entries");
const wrapOf = makeFunctionReference<"query">("_embedded/keyrings:wrap");
const uploadUrl = makeFunctionReference<"mutation">("vaults:uploadUrl");
const attach = makeFunctionReference<"mutation">("vaults:attach");
const attachPlain = makeFunctionReference<"mutation">("vaults:attachPlain");
const files = makeFunctionReference<"query">("vaults:files");
const titled = makeFunctionReference<"mutation">("vaults:titled");
const retitled = makeFunctionReference<"mutation">("vaults:retitled");
const memosOf = makeFunctionReference<"query">("vaults:memos");

/** The sealed file's size: 16 of its 64 KiB chunks. */
const FILE = 1 << 20;
const CHUNK = 64 * 1024;
const SEALED = CHUNK + 16;
const HEADER = 22;

type Pay = { owner: string; salary: number };
type Secret = { _id: string; n: number; pay: unknown };
type Filed = {
  n: number;
  file: GenericId<"_storage">;
  url: string | null;
  size: number | null;
  contentType: string | null;
};
/** What a device-local URL serves. */
type Resolved = { type: string; bytes: ArrayBuffer };
type Usage = {
  calls: number;
  read: number;
  written: number;
  readBytes: number;
  writtenBytes: number;
};

/**
 * One Convex Auth user the check plays: its session's tokens, its user id and its device. Convex
 * Auth's access token lives 60 s, so a provider's first read answers the token held and each later
 * one rotates it, as Convex Auth's client refreshes.
 */
class Member {
  constructor(
    private readonly hosted: ConvexHttpClient,
    readonly name: string,
    readonly user: string,
    private access: string,
    private refreshToken: string,
    public device: Replica,
  ) {}

  /** A token provider for one `setAuth`. */
  provider(): () => Promise<string> {
    let read = 0;
    return async () => (read++ === 0 ? this.access : await this.rotate());
  }

  async rotate(): Promise<string> {
    const rotated = record(
      await this.hosted.mutation(refresh, { refreshToken: this.refreshToken }),
    );
    const tokens = rotated?.kind === "rotated" ? record(rotated.tokens) : undefined;
    const access = text(tokens?.accessToken);
    const refreshToken = text(tokens?.refreshToken);
    if (access === undefined || refreshToken === undefined)
      throw new Error(`refreshSession answered ${JSON.stringify(rotated)}`);
    this.access = access;
    this.refreshToken = refreshToken;
    return access;
  }
}

/**
 * The `sealed` product check ({@link Call}, {@link Delivered}, {@link Held}): three Convex Auth
 * users, each on a device of its own. A creates a vault (its audience keyring rooted at the
 * membership's commit), adds B (one wrap) and writes `scale` rows whose pay is
 * `e.sealed(v.object({ owner, salary }), "vault")`, and as many rows of the same pay plain:
 *
 * 1. `opened`: B's device answers every row's plaintext;
 * 2. `refused`: C, no member, answers every row, each pay its envelope in place ({@link Delivered});
 * 3. `stored`: the deployment's copy of each sealed row, read by a plain Convex client, holds
 *    bytes carrying neither the owner nor the salary;
 * 4. `reopened`: B's store, closed and reopened offline, answers every row's plaintext from the
 *    keys it kept wrapped.
 *
 * 5. `outbox`: an offline sealed write left unsent, and a device action's `runMutation` of one,
 *    hold no plaintext in any file of its store's directory, a scan that finds a marker planted in
 *    a scratch file there, in that file alone (the store seals its outbox and rows under its key,
 *    so no plain write is a control);
 * 6. `unsealed`: a vault's first sealed write before its keyring is rooted waits online for
 *    the root's answer, refusing nothing, and the deployment runs it once, sealed ({@link Unkeyed});
 * 7. `titled` ({@link Opened}, {@link Projected}): A creates a memo, a sealed collaborative text,
 *    through `ctx.open`, and edits it the same way, as the notes demo titles a page in a private
 *    space; the deployment holds the one row with its text sealed, and A's device reads the edit;
 * 8. `pending`: the inviter's `add` of B, whom its device pins no root of, runs on its device, which
 *    holds the membership row it inserted with the vault (docs/spec/sync/pages.yaml, Release), and
 *    commits; it owes no `Add` and no wrap of B, and `_embedded/keys:state` lists B in `unverified`
 *    as `unpinned` ({@link Added}, {@link Trusted}, {@link Unlocked});
 * 9. `forged`: the deployment's own insert of a membership row through the replicated builders
 *    refuses `EMBEDDED_UNHELD`, writing nothing; one written around them and delivered to the
 *    inviter wraps nobody, so C, whom it names, stays refused ({@link Added});
 * 10. `exact`: the pending add leaves no `Add` of B and B unwrapped, and the inviter's pin of B's
 *    fingerprint (`_embedded/keys:unlock`) appends twice, a `Pin` of B to its account's log and one
 *    `Add` of B with B's one wrap to the vault's, and `unverified` names B no more ({@link Added},
 *    {@link Trusted});
 * 11. `touched`: the inviter's write to the forged row appends nothing ({@link Added});
 * 12. `unread`: a run that reads a row the device does not hold and then inserts a membership
 *     refuses `EMBEDDED_UNHELD` and writes no row;
 * 13. `restarted`: the inviter adds D offline and closes before anything is sent; reopened
 *     online, the add is pending, D in `unverified`, and the inviter's pin of D's fingerprint
 *     leaves exactly one `Add` of D and D's wrap;
 * 14. `forwarded`: B's `remove` of D, B's device holding none of the vault's membership rows,
 *     throws there and is the deployment's to decide, which refuses it `EMBEDDED_UNHELD`, deleting
 *     no row and appending nothing ({@link Added});
 * 15. `removed`: the inviter's `remove` of D, run on its own device, appends once: one `Remove` of
 *     D and one fresh generation, which every later write seals under;
 * 16. `file` ({@link File}, {@link Served}): A posts a 1 MiB file to a local upload URL and names
 *     it in `e.sealed(v.id("_storage"), "vault")`; the deployment's object holds none of its
 *     plaintext and spans 16 B more per 64 KiB chunk, a 22-byte header and `last`; B's device
 *     serves its URL opened under its own content type, its `_storage` row the envelope's; C is
 *     refused `EMBEDDED_UNHELD`. A then names a second, plain file from a plain argument in the
 *     same keyed vault's sealed file field (`vaults:attachPlain`): its record states it plain
 *     ({@link Stated}), so the call is refused `EMBEDDED_INVALID_ARGUMENT` and the deployment
 *     holds no row of it.
 * 17. `keys` ({@link Unlocked}, {@link Unlock}): A's first device shows its link and recovery
 *     codes through `_embedded/keys:state`; a fresh device of A, signed in anew, reads `locked`
 *     and joins by the link code through `_embedded/keys:unlock`, then one more resets by the
 *     recovery code, each reading `unlocked` after; the device the reset dropped reads `locked`
 *     and rejoins by the reset device's new link code in exactly one keyring append; no frame
 *     either sends carries a code, and the deployment runs no `_embedded/keys` function.
 * 18. `refreshed` ({@link Unlock}): E and F add each other to vaults of their own, as the notes
 *     demo's verify card has two people, and each pins the other's fingerprint once its access
 *     token is past its 60 s: each pin's append meets the deployment's `AuthError`, which keeps the
 *     deployment in reach, so the call waits for the append and answers, never `EMBEDDED_UNHELD`.
 * 19. `recorded` ({@link Traced}): every client above has its trace heard, as a shown devtools
 *     panel hears it, and mirrored into an OpenTelemetry tracer; no span, attribute, event or
 *     exported call holds a code typed into `_embedded/keys:unlock` or the outbox stage's sealed
 *     plaintext, and both hold the plain control's function, `vaults:ledger`, since a call's span
 *     carries its function's name and no image of its arguments.
 *
 * Counted, from the function log: the calls, documents and bytes the sealed writes and the plain
 * ones read and wrote, and the keyring calls each step cost. Waits end on their answers;
 * `EMBEDDED_CHECKS_SETTLE_MS` bounds each as a hang guard.
 */
export class SealedCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs } = this.setting;
    const verdict = new Verdict(out, scale, "sealed");
    verdict.watch();
    if (out === undefined)
      verdict.fail("the sealed check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    let stage = "sign-up";
    let seen = "";
    const bounded = <T>(promise: Promise<T>): Promise<T> =>
      Promise.race([
        promise,
        new Promise<never>((_, reject) => {
          setTimeout(
            () => reject(new Error(`the ${stage} stage stalled past ${settleMs} ms: ${seen}`)),
            settleMs,
          );
        }),
      ]);

    const recorded = new Recorded();
    const members: Member[] = [];
    for (const name of ["a", "b", "c", "d", "e", "f"]) {
      const answer: unknown = await hosted.mutation(signUp, {
        username: `sealed-${run}-${name}`,
        password: `sealed-${run}-password`,
      });
      const tokens = record(record(answer)?.tokens);
      const unsigned = (): never => verdict.fail(`a sign-up answered ${JSON.stringify(answer)}`);
      const token = text(tokens?.accessToken) ?? unsigned();
      const refreshToken = text(tokens?.refreshToken) ?? unsigned();
      const user = text(tokens?.userId) ?? unsigned();
      const device = new Replica(join(stores, `sealed-${run}-${name}`, "store.db"), url, {
        recorded,
      });
      await device.open(true);
      const member = new Member(hosted, name, user, token, refreshToken, device);
      const admitted = new Promise<boolean>((resolve) => device.auth(member.provider(), resolve));
      if (!(await bounded(admitted))) verdict.fail(`${name} was not admitted`);
      members.push(member);
    }
    const verifiers = members.splice(4);
    const [a, b, c, d] = members;
    if (a === undefined || b === undefined || c === undefined || d === undefined)
      verdict.fail("too few members");
    const code = (error: unknown): string =>
      text(record(error)?.code) ??
      text(record(record(error)?.data)?.code) ??
      String(error).slice(0, 300);

    /** A watch's typed refusal ends the run at the step that waits on it. */
    const watchRefused = (error: unknown): never =>
      verdict.fail(`${stage}: a watch was refused ${code(error)}`);
    const watcher = new ConvexClient(url);
    watcher.setAuth(a.provider());
    const rooted = (args: Record<string, unknown>): Promise<void> =>
      bounded(
        new Promise<void>((resolve) => {
          new Stopper().watch((stop) =>
            watcher.onUpdate(
              find,
              args,
              (roots: unknown) => {
                if (!Array.isArray(roots) || roots.length === 0) return;
                stop();
                resolve();
              },
              watchRefused,
            ),
          );
        }),
      );
    const used = (since: number, until: number): Record<string, Usage> => {
      const usage: Record<string, Usage> = {};
      for (const event of marks.lines(since)) {
        if (Number(event.timestamp) >= until) continue;
        const identifier = String(event.identifier);
        if (identifier === "sequencer:mark") continue;
        const stats = record(event.usageStats) ?? {};
        const each = (usage[identifier] ??= {
          calls: 0,
          read: 0,
          written: 0,
          readBytes: 0,
          writtenBytes: 0,
        });
        each.calls += 1;
        each.read += Number(stats.databaseReadDocuments ?? 0);
        each.written += Number(stats.databaseWriteDocuments ?? 0);
        each.readBytes += Number(stats.databaseReadBytes ?? 0);
        each.writtenBytes += Number(stats.databaseWriteBytes ?? 0);
      }
      return usage;
    };
    const measure = async (op: () => Promise<void>): Promise<Record<string, Usage>> => {
      const since = await marks.fence(hosted);
      await op();
      const until = await marks.fence(hosted);
      return used(since, until);
    };

    const appends = (usage: Record<string, Usage>): number =>
      usage["_embedded/keyrings:append"]?.calls ?? 0;
    const roster_ = new ConvexHttpClient(url);
    const rootOf = async (user: string): Promise<string> =>
      text(((await roster_.query(find, { user })) as unknown[])[0]) ??
      verdict.fail(`no account root of ${user}`);
    /** How many `Add` entries of the account root `member` a page of a keyring's log holds. */
    const addsIn = (page: unknown, member: string): number => {
      const entries = record(page)?.entries;
      let adds = 0;
      for (const entry of Array.isArray(entries) ? entries : []) {
        const bytes = record(entry)?.bytes;
        if (!(bytes instanceof ArrayBuffer)) continue;
        const { op } = readEntry(new Reader(new Uint8Array(bytes))).body;
        if (op.op === "add" && Hex.encode(op.member.key) === member) adds += 1;
      }
      return adds;
    };
    /** How many `Add` entries of `user`'s account the vault's keyring holds, as A reads it. */
    const addsOf = async (vault: string, user: string): Promise<number> => {
      roster_.setAuth(await a.rotate());
      const roots = (await roster_.query(find, {
        name: { table: "vaults", row: vault },
      })) as unknown[];
      const root = text(roots[0]);
      if (root === undefined) return 0;
      return addsIn(
        await roster_.query(entriesOf, { root, from: 0, count: 256 }),
        await rootOf(user),
      );
    };
    /** How many `Remove` entries of `user`'s account, and how many `Key` entries, the vault's keyring holds. */
    const removalsOf = async (user: string): Promise<{ removes: number; keys: number }> => {
      roster_.setAuth(await a.rotate());
      const roots = (await roster_.query(find, {
        name: { table: "vaults", row: vault },
      })) as unknown[];
      const root = text(roots[0]);
      const counted = { removes: 0, keys: 0 };
      if (root === undefined) return counted;
      const member = await rootOf(user);
      const log = record(await roster_.query(entriesOf, { root, from: 0, count: 256 }));
      for (const entry of Array.isArray(log?.entries) ? log.entries : []) {
        const bytes = record(entry)?.bytes;
        if (!(bytes instanceof ArrayBuffer)) continue;
        const { op } = readEntry(new Reader(new Uint8Array(bytes))).body;
        if (op.op === "remove" && Hex.encode(op.member.key) === member) counted.removes += 1;
        if (op.op === "key") counted.keys += 1;
      }
      return counted;
    };
    /** Whether the deployment holds `member`'s wrap of the vault's newest generation. */
    const wrapped = async (vault: string, member: Member): Promise<boolean> => {
      roster_.setAuth(await a.rotate());
      const own = new ConvexHttpClient(url);
      own.setAuth(await member.rotate());
      const roots = (await roster_.query(find, {
        name: { table: "vaults", row: vault },
      })) as unknown[];
      const root = text(roots[0]);
      if (root === undefined) return false;
      try {
        return (await own.query(wrapOf, { root, member: await rootOf(member.user) })) !== null;
      } catch {
        return false;
      }
    };
    /** Ends when the deployment holds `member`'s wrap of the vault's newest generation. */
    const landed = async (
      vault: string,
      member: Member,
      from: string | null = null,
    ): Promise<void> => {
      roster_.setAuth(await a.rotate());
      const roots = (await roster_.query(find, {
        name: { table: "vaults", row: vault },
      })) as unknown[];
      const root = text(roots[0]) ?? verdict.fail("the vault has no keyring");
      const args = { root, member: await rootOf(member.user) };
      // A first wrap waits on the `Add` that names the member: until it lands, the wrap's
      // refusal is the deployment's true answer.
      if (from === null)
        await bounded(
          new Promise<void>((resolve) => {
            new Stopper().watch((stop) =>
              watcher.onUpdate(
                entriesOf,
                { root, from: 0, count: 256 },
                (page: unknown) => {
                  if (addsIn(page, args.member) === 0) return;
                  stop();
                  resolve();
                },
                watchRefused,
              ),
            );
          }),
        );
      const own = new ConvexClient(url);
      own.setAuth(member.provider());
      await bounded(
        new Promise<void>((resolve) => {
          new Stopper().watch((stop) =>
            own.onUpdate(
              wrapOf,
              args,
              (wrap: unknown) => {
                if (wrap === null || text(record(wrap)?.key) === from) return;
                stop();
                resolve();
              },
              watchRefused,
            ),
          );
        }),
      );
      await own.close();
    };
    /** The key of `member`'s wrap of the vault's newest generation the deployment holds. */
    const keyOf = async (vault: string, member: Member): Promise<string | null> => {
      const own = new ConvexHttpClient(url);
      roster_.setAuth(await a.rotate());
      own.setAuth(await member.rotate());
      const roots = (await roster_.query(find, {
        name: { table: "vaults", row: vault },
      })) as unknown[];
      const root = text(roots[0]) ?? verdict.fail("the vault has no keyring");
      const wrap = await own.query(wrapOf, { root, member: await rootOf(member.user) });
      return text(record(wrap)?.key) ?? null;
    };
    stage = "accounts";
    for (const member of members) await rooted({ user: member.user });

    stage = "refreshed";
    // E and F add each other now, on fresh tokens, and pin each other once those lapsed, near the
    // end (docs/spec/mutations/online.yaml, Offline).
    const [e, f] = verifiers;
    if (e === undefined || f === undefined) verdict.fail("too few verifiers");
    for (const member of verifiers) await rooted({ user: member.user });
    for (const [adder, added] of [
      [e, f],
      [f, e],
    ] as const) {
      const room = text(
        await bounded(adder.device.mutation(create, { run: `${run}-${adder.name}` })),
      );
      await bounded(adder.device.mutation(add, { vault: room ?? "", user: added.user }));
      await bounded(adder.device.idle());
    }
    const lapsed = new Promise((resolve) => setTimeout(resolve, 65_000));

    stage = "create";
    let own: unknown;
    const created = await measure(async () => {
      own = await bounded(a.device.mutation(create, { run }));
      await bounded(a.device.idle());
    });
    const vault =
      text(await hosted.query(named, { run })) ??
      verdict.fail("the deployment holds no vault of the run");
    await rooted({ name: { table: "vaults", row: vault } });

    stage = "unsealed";
    // A vault's first sealed write, made before the deployment filed it or rooted its keyring,
    // waits on the device for those answers while online, and reaches the deployment sealed.
    let early = "";
    const unsealed = await measure(async () => {
      const fresh = text(await bounded(a.device.mutation(create, { run: `${run}-early` }))) ?? "";
      try {
        await bounded(
          a.device.mutation(write, { vault: fresh, n: 0, pay: { owner: a.user, salary: 1 } }),
        );
        early = "written";
      } catch (error) {
        early = code(error);
      }
      await bounded(a.device.idle());
    });
    if (early !== "written")
      verdict.fail(`unsealed: the unrooted vault's sealed write online answered ${early}`);
    const earlyHolder = new ConvexHttpClient(url);
    earlyHolder.setAuth(await a.rotate());
    const earlyVault =
      text(await hosted.query(named, { run: `${run}-early` })) ??
      verdict.fail("the deployment holds no vault of the early run");
    const earlyStored = ((await earlyHolder.query(list, { vault: earlyVault })) as Secret[]).filter(
      (row) => row.n === 0,
    );
    const earlySealed = earlyStored.filter(
      (row) =>
        row.pay instanceof ArrayBuffer &&
        !new TextDecoder("latin1").decode(row.pay).includes(a.user),
    ).length;
    if (earlyStored.length !== 1 || earlySealed !== 1)
      verdict.fail(
        `unsealed: the deployment holds ${earlyStored.length} rows of the early write, ${earlySealed} sealed, not one`,
      );

    stage = "titled";
    // A sealed collaborative field written through `ctx.open`: the deployment's insert holds the
    // marker of the device's result until the push's image replaces it, so its validator admits
    // bytes (docs/spec/runtime/schema.yaml, Projected).
    let retitledAt = "";
    const titledUsage = await measure(async () => {
      try {
        const memo = await bounded(
          a.device.mutation(titled, { vault: text(own) ?? vault, n: 0, text: "First title" }),
        );
        await bounded(a.device.idle());
        await bounded(
          a.device.mutation(retitled, {
            memo: text(memo) ?? verdict.fail("titled: the insert answered no memo"),
            text: "Second title",
          }),
        );
        await bounded(a.device.idle());
        retitledAt = "written";
      } catch (error) {
        retitledAt = code(error);
      }
    });
    const memoHolder = new ConvexHttpClient(url);
    memoHolder.setAuth(await a.rotate());
    const storedMemos = (await memoHolder.query(memosOf, { vault })) as Array<{ memo: unknown }>;
    const sealedMemos = storedMemos.filter(
      (row) =>
        row.memo instanceof ArrayBuffer &&
        !new TextDecoder("latin1").decode(row.memo).includes("title"),
    ).length;
    const shownMemos = (await bounded(
      a.device.query(memosOf, { vault: text(own) ?? vault }),
    )) as Array<{
      memo: unknown;
    }>;
    if (
      retitledAt !== "written" ||
      storedMemos.length !== 1 ||
      sealedMemos !== 1 ||
      shownMemos[0]?.memo !== "Second title"
    )
      verdict.fail(
        `titled: the memo written through ctx.open answered ${retitledAt}; the deployment holds ${storedMemos.length} memos, ${sealedMemos} sealed, and A's device shows ${JSON.stringify(shownMemos[0]?.memo)}`,
      );

    stage = "pending";
    // The inviter's device holds the membership row it inserted with the vault
    // (docs/spec/sync/pages.yaml, Release), so it runs `add` and commits it; it pins no root of B,
    // so the add is pending: no `Add`, no wrap, and B in `keys.state.unverified`
    // (docs/spec/sync/keys.yaml, Added, Trusted).
    const rosters = new ConvexHttpClient(url);
    rosters.setAuth(await a.rotate());
    /** Ends once `device`'s keys list `member` as a pending add whose key it has not pinned. */
    const unverifiedOf = (device: Replica, member: Member): Promise<void> =>
      bounded(
        new Promise<void>((resolve) => {
          new Stopper().watch((stop) =>
            device.watch<unknown>(
              keysState,
              {},
              (state) => {
                const unverified = record(state)?.unverified;
                const listed = Array.isArray(unverified)
                  ? unverified.map(record).find((each) => each?.user === member.user)
                  : undefined;
                if (listed?.kind !== "unpinned") return;
                stop();
                resolve();
              },
              watchRefused,
            ),
          );
        }),
      );
    /** `device` pins `member`'s account by its fingerprint, as a scan of their code does. */
    const pin = async (device: Replica, member: Member): Promise<void> => {
      const shown = record(await bounded(member.device.query(keysState, {})));
      const fingerprint =
        text(shown?.fingerprint) ?? verdict.fail(`${stage}: ${member.name} shows no fingerprint`);
      await bounded(device.mutation(keysUnlock, { value: fingerprint }));
    };
    const pendingAdd = await measure(async () => {
      await bounded(a.device.mutation(add, { vault: text(own) ?? vault, user: b.user }));
      await bounded(a.device.idle());
      await unverifiedOf(a.device, b);
    });
    const exact = {
      pendingAppends: appends(pendingAdd),
      pendingAdds: await addsOf(vault, b.user),
      pendingWrapped: await wrapped(vault, b),
      appends: 0,
      adds: 0,
    };
    if (exact.pendingAppends !== 0 || exact.pendingAdds !== 0 || exact.pendingWrapped)
      verdict.fail(
        `pending: the add of B, whom A pins no root of, appended ${exact.pendingAppends} times and left ${exact.pendingAdds} Adds of B and B ${exact.pendingWrapped ? "wrapped" : "unwrapped"}`,
      );

    stage = "add";
    // The inviter's pin of B's fingerprint, a `Pin` in its account's log, heals the pending add: its
    // device owes the `Add` of B and B's wrap (docs/spec/sync/keys.yaml, Added, Trusted, Unlock).
    const added = await measure(async () => {
      await pin(a.device, b);
      await bounded(a.device.idle());
      await landed(vault, b);
    });
    exact.appends = appends(added);
    exact.adds = await addsOf(vault, b.user);
    const unverified = record(await bounded(a.device.query(keysState, {})))?.unverified;
    if (exact.appends !== 2 || exact.adds !== 1)
      verdict.fail(
        `add: the pin of B appended ${exact.appends} times and the keyring holds ${exact.adds} Adds of B`,
      );
    if (!Array.isArray(unverified) || unverified.some((each) => record(each)?.user === b.user))
      verdict.fail(
        `add: after the pin of B, A's keys list ${JSON.stringify(unverified)} unverified`,
      );
    stage = "forged";
    // The deployment inserts C's membership itself and delivers it to the inviter, whose device
    // signs nothing for it: C stays refused below.
    const forgedSeen = bounded(
      new Promise<string>((resolve) => {
        new Stopper().watch((stop) =>
          a.device.watch<Array<{ _id: string; user: string }>>(
            roster,
            { vault },
            (rows) => {
              const row = rows.find((each) => each.user === c.user);
              if (row === undefined) return;
              stop();
              resolve(row._id);
            },
            watchRefused,
          ),
        );
      }),
    );
    let builders = "";
    try {
      await hosted.mutation(forge, { vault, user: c.user });
      builders = "inserted";
    } catch (error) {
      builders = code(error);
    }
    if (builders !== "EMBEDDED_UNHELD")
      verdict.fail(`forged: the deployment's own insert through the builders answered ${builders}`);
    await hosted.mutation(forgeAround, { vault, user: c.user });
    const forgedRow = await forgedSeen;
    const forgedRows = ((await rosters.query(roster, { vault })) as Array<{ user: string }>).filter(
      (row) => row.user === c.user,
    ).length;
    if (forgedRows !== 1)
      verdict.fail(
        `forged: the deployment holds ${forgedRows} membership rows of C, not the one written around the builders`,
      );
    await bounded(a.device.idle());

    stage = "touched";
    // A write to the membership row the deployment filed is no insert: it adds nobody
    // (docs/spec/sync/keys.yaml, Added).
    const touchedUsage = await measure(async () => {
      await bounded(a.device.mutation(touch, { member: forgedRow }));
      await bounded(a.device.idle());
    });
    const touched = { appends: appends(touchedUsage), adds: await addsOf(vault, c.user) };
    if (touched.appends !== 0 || touched.adds !== 0)
      verdict.fail(
        `touched: a write to the forged row appended ${touched.appends} times and the keyring holds ${touched.adds} Adds of C`,
      );

    stage = "unread";
    // A run that reads a row the device does not hold and then inserts a membership refuses
    // EMBEDDED_UNHELD, on the device or on the deployment it was forwarded to, writing nothing.
    const other =
      text(await hosted.mutation(bare, { run: `${run}-other` })) ??
      verdict.fail("the deployment made no other vault");
    let unread = "";
    await measure(async () => {
      try {
        await bounded(a.device.mutation(addAfterRead, { vault, user: d.user, other }));
        unread = "added";
      } catch (error) {
        unread = code(error);
      }
      await bounded(a.device.idle());
    });
    rosters.setAuth(await a.rotate());
    const unreadRows = (await rosters.query(roster, { vault })) as Array<{ user: string }>;
    const unreadAdds = await addsOf(vault, d.user);
    if (unread !== "EMBEDDED_UNHELD")
      verdict.fail(`unread: the add after a withheld read answered ${unread}`);
    if (unreadRows.some((row) => row.user === d.user) || unreadAdds !== 0)
      verdict.fail(`unread: the refused add wrote D's row or left ${unreadAdds} Adds of D`);

    stage = "restarted";
    // The inviter commits D's membership offline and closes before anything is sent; reopened
    // online, the owe its outbox holds appends exactly one Add of D and its one wrap.
    let stopHeld = (): void => undefined;
    await bounded(
      new Promise<void>((resolve) => {
        stopHeld = a.device.watch<Array<{ user: string }>>(
          roster,
          { vault },
          (rows) => {
            if (rows.some((row) => row.user === a.user)) resolve();
          },
          watchRefused,
        );
      }),
    );
    await a.device.online(false);
    await bounded(a.device.mutation(add, { vault, user: d.user }));
    stopHeld();
    await a.device.close();
    const reopenedWriter = new Replica(join(stores, `sealed-${run}-a`, "store.db"), url, {
      recorded,
    });
    await reopenedWriter.open(true);
    a.device = reopenedWriter;
    const restartedUsage = await measure(async () => {
      if (
        !(await bounded(
          new Promise<boolean>((resolve) => reopenedWriter.auth(a.provider(), resolve)),
        ))
      )
        verdict.fail("a was not admitted again");
      await bounded(reopenedWriter.idle());
      await unverifiedOf(reopenedWriter, d);
      await pin(reopenedWriter, d);
      await bounded(reopenedWriter.idle());
      await landed(vault, d);
    });
    const restarted = { appends: appends(restartedUsage), adds: await addsOf(vault, d.user) };
    if (restarted.adds !== 1)
      verdict.fail(`restarted: the keyring holds ${restarted.adds} Adds of D after a restart`);

    stage = "forwarded";
    // B's device holds none of the vault's membership rows, so its `remove` throws there and the
    // call is the deployment's to decide; the deployment refuses it EMBEDDED_UNHELD, deleting no
    // row, so no deployment run chooses whom a device re-keys away (docs/spec/sync/keys.yaml,
    // Added).
    const before = await removalsOf(d.user);
    let unheldRemove = "";
    const forwardedUsage = await measure(async () => {
      try {
        await bounded(b.device.mutation(remove, { vault, user: d.user }));
        unheldRemove = "removed";
      } catch (error) {
        unheldRemove = code(error);
      }
      await bounded(b.device.idle());
    });
    rosters.setAuth(await a.rotate());
    const kept = (await rosters.query(roster, { vault })) as Array<{ user: string }>;
    const forwarded = {
      answered: unheldRemove,
      appends: appends(forwardedUsage),
      ...(await removalsOf(d.user)),
      kept: kept.some((row) => row.user === d.user),
    };
    if (unheldRemove !== "EMBEDDED_UNHELD")
      verdict.fail(`forwarded: B's unheld remove answered ${unheldRemove}`);
    if (!forwarded.kept || forwarded.appends !== 0 || forwarded.keys !== before.keys)
      verdict.fail(
        `forwarded: the refused remove ${forwarded.kept ? "kept" : "deleted"} D's row, appended ${forwarded.appends} times and left ${forwarded.keys - before.keys} new generations`,
      );

    stage = "removed";
    // Holding the membership rows, the inviter's own device runs `remove`, and its own commit owes
    // one `Remove` of D and one fresh generation (docs/spec/sync/keys.yaml, Added).
    let stopMembers = (): void => undefined;
    await bounded(
      new Promise<void>((resolve) => {
        stopMembers = a.device.watch<Array<{ user: string }>>(
          roster,
          { vault },
          (rows) => {
            if (rows.some((row) => row.user === a.user)) resolve();
          },
          watchRefused,
        );
      }),
    );
    const keyed = await keyOf(vault, a);
    const removedUsage = await measure(async () => {
      await bounded(a.device.mutation(remove, { vault, user: d.user }));
      await bounded(a.device.idle());
      await landed(vault, a, keyed);
    });
    stopMembers();
    const removed = { appends: appends(removedUsage), ...(await removalsOf(d.user)) };
    if (removed.appends !== 1 || removed.removes !== 1 || removed.keys !== before.keys + 1)
      verdict.fail(
        `removed: the device's remove appended ${removed.appends} times and the keyring holds ${removed.removes} Removes of D and ${removed.keys - before.keys} new generations`,
      );

    stage = "write";
    const pays: Pay[] = Array.from({ length: scale }, (_, n) => ({
      owner: a.user,
      salary: 1000 + n,
    }));
    const sealed = await measure(async () => {
      for (const [n, pay] of pays.entries())
        await bounded(a.device.mutation(write, { vault, n, pay }));
      await bounded(a.device.idle());
    });
    const plain = await measure(async () => {
      for (const [n, pay] of pays.entries())
        await bounded(a.device.mutation(ledger, { vault, n, pay }));
      await bounded(a.device.idle());
    });

    const opens = (rows: Secret[]): number =>
      rows.filter((row) => {
        const pay = record(row.pay);
        const expected = pays[row.n];
        return (
          expected !== undefined && pay?.owner === expected.owner && pay.salary === expected.salary
        );
      }).length;
    const pending = { member: 0, file: 0 };
    /**
     * The device's watch of the vault's rows, held until the device closes so its store keeps them: its first answer of every row, or its first refusal;
     * a member's `EMBEDDED_UNHELD` before its wrap lands is counted and waited past.
     */
    const answered = (
      device: Replica,
      member: boolean,
    ): Promise<{ rows?: Secret[]; error?: string }> =>
      bounded(
        new Promise((resolve) => {
          new Stopper().watch((stop) =>
            device.watch<Secret[]>(
              list,
              { vault },
              (rows) => {
                seen = `${rows.length} rows, ${opens(rows)} open`;
                if (rows.length < scale) return;
                resolve({ rows });
              },
              (error: unknown) => {
                seen = code(error) + String(error).slice(0, 160);
                if (member && code(error) === "EMBEDDED_UNHELD") {
                  pending.member += 1;
                  return;
                }
                stop();
                resolve({ error: code(error) });
              },
            ),
          );
        }),
      );

    stage = "opened";
    const writer = await answered(a.device, true);
    if (writer.rows === undefined || opens(writer.rows) !== scale)
      verdict.fail(
        `opened: the writer's device answered ${writer.error ?? `${opens(writer.rows ?? [])} of ${scale}`}`,
      );
    const opened = await answered(b.device, true);
    if (opened.rows === undefined || opens(opened.rows) !== scale)
      verdict.fail(
        `opened: the member's device answered ${opened.error ?? `${opens(opened.rows ?? [])} of ${scale}`}`,
      );

    stage = "refused";
    const refused = await answered(c.device, false);
    const enveloped = (refused.rows ?? []).filter((row) => row.pay instanceof ArrayBuffer).length;
    if (refused.rows === undefined || enveloped !== scale)
      verdict.fail(
        `refused: the non-member's device answered ${refused.error ?? `${enveloped} of ${refused.rows?.length ?? 0} rows enveloped`}`,
      );

    stage = "stored";
    const holder = new ConvexHttpClient(url);
    holder.setAuth(await a.rotate());
    const stored = (await holder.query(list, { vault })) as Secret[];
    const leaked = stored.filter((row) => {
      if (!(row.pay instanceof ArrayBuffer)) return true;
      const bytes = new TextDecoder("latin1").decode(row.pay);
      const salary = pays[row.n]?.salary;
      return bytes.includes(a.user) || (salary !== undefined && bytes.includes(String(salary)));
    });
    if (stored.length !== scale || leaked.length > 0)
      verdict.fail(`stored: ${leaked.length} of ${stored.length} stored rows are no envelope`);
    const envelope = stored[0]?.pay instanceof ArrayBuffer ? stored[0].pay.byteLength : 0;

    stage = "file";
    const filling = `file-${run}-plaintext `;
    const plaintext = Buffer.alloc(FILE, filling);
    const fileType = "application/x-sealed-check";
    let fileId = "";
    const filed = await measure(async () => {
      const posted =
        text(await bounded(a.device.mutation(uploadUrl, {}))) ?? verdict.fail("no upload URL");
      fileId = (await a.device.upload(posted, new Blob([plaintext], { type: fileType }))).storageId;
      await bounded(a.device.mutation(attach, { vault, n: 0, file: fileId }));
      await bounded(a.device.idle());
    });
    const uploaded = await bounded(
      new Promise<Filed>((resolve) => {
        new Stopper().watch((stop) =>
          watcher.onUpdate(files, { vault }, (rows: unknown) => {
            const row = Array.isArray(rows) ? (rows[0] as Filed | undefined) : undefined;
            if (row?.url === null || row?.url === undefined || row.size === null) return;
            stop();
            resolve(row);
          }),
        );
      }),
    );
    const object = Buffer.from(await (await fetch(uploaded.url ?? "")).arrayBuffer());
    const body = object.length - HEADER;
    const chunks = Math.floor(body / SEALED);
    const wire = {
      plain: FILE,
      stored: object.length,
      header: HEADER,
      chunks,
      perChunk: (chunks * SEALED - FILE) / chunks,
      last: body % SEALED,
      contentType: uploaded.contentType,
    };
    if (object.includes(Buffer.from(filling)))
      verdict.fail("file: the deployment's object holds the file's plaintext");
    if (chunks !== FILE / CHUNK || wire.perChunk !== 16 || uploaded.size !== object.length)
      verdict.fail(`file: the stored object spans ${JSON.stringify(wire)}`);
    if (uploaded.contentType !== "application/octet-stream")
      verdict.fail(`file: the deployment stores it as ${uploaded.contentType}`);
    /**
     * The device's watch of the vault's file rows, until it answers a URL the device minted, read
     * while the watch holds it (files/reads.yaml, Local: a URL given up is removed), or a refusal;
     * a member's `EMBEDDED_UNHELD` is counted and waited past. Each answer it gave is kept in
     * `trail`, and half the settle bound ends the wait with the last one.
     */
    const fileAnswer = (
      device: Replica,
      member: boolean,
    ): Promise<{ row?: Filed; served?: Resolved; error?: string; trail: string[] }> =>
      new Promise((resolve) => {
        const trail: string[] = [];
        let last: Filed | undefined;
        const watching = new Stopper();
        const end = (answer: { row?: Filed; served?: Resolved; error?: string }) => {
          clearTimeout(bound);
          watching.stop();
          resolve({ ...answer, trail });
        };
        const bound = setTimeout(() => end({ row: last }), settleMs / 2);
        watching.watch(() =>
          device.watch<Filed[]>(
            files,
            { vault },
            (rows) => {
              const row = rows[0];
              trail.push(`url ${String(row?.url).slice(0, 40)}`);
              last = row;
              const url = row?.url;
              if (url?.startsWith("blob:") === true)
                void device.resolve(url).then((served) => end({ row, served }));
            },
            (error: unknown) => {
              trail.push(`refused ${code(error)}`);
              if (member && code(error) === "EMBEDDED_UNHELD") {
                pending.file += 1;
                return;
              }
              end({ error: code(error) });
            },
          ),
        );
      });
    const downloaded = await fileAnswer(b.device, true);
    const { served } = downloaded;
    if (served === undefined)
      verdict.fail(`file: the member's device answered ${downloaded.error ?? "no URL it serves"}`);
    else if (!Buffer.from(served.bytes).equals(plaintext) || served.type !== fileType)
      verdict.fail(
        `file: the member's URL serves ${served.bytes.byteLength} bytes of ${served.type}, not the file`,
      );
    if (downloaded.row !== undefined && downloaded.row.size !== object.length)
      verdict.fail(`file: the member's _storage row names ${downloaded.row.size} bytes`);
    const withheld = await fileAnswer(c.device, false);
    if (withheld.error !== "EMBEDDED_UNHELD")
      verdict.fail(
        `file: the non-member's device answered ${withheld.error ?? JSON.stringify(withheld.row)}`,
      );
    const plainPosted =
      text(await bounded(a.device.mutation(uploadUrl, {}))) ?? verdict.fail("no upload URL");
    const plainId = (
      await a.device.upload(plainPosted, new Blob([filling], { type: "text/plain" }))
    ).storageId;
    let plainAnswer = "";
    try {
      await bounded(a.device.mutation(attachPlain, { vault, n: 1, file: plainId }));
      plainAnswer = "written";
    } catch (error) {
      plainAnswer = code(error);
    }
    await bounded(a.device.idle());
    holder.setAuth(await a.rotate());
    const plainRows = ((await holder.query(files, { vault })) as Filed[]).filter(
      (row) => row.n === 1,
    ).length;
    if (plainAnswer !== "EMBEDDED_INVALID_ARGUMENT" || plainRows !== 0)
      verdict.fail(
        `file: a plain file named in the keyed vault answered ${plainAnswer} and the deployment holds ${plainRows} rows of it`,
      );
    const file = {
      wire,
      member: { bytes: served?.bytes.byteLength, type: served?.type, size: downloaded.row?.size },
      nonMember: withheld.error,
      plain: { answered: plainAnswer, rows: plainRows },
      trail: { member: downloaded.trail, nonMember: withheld.trail },
      usage: filed,
    };

    stage = "invitee";
    // B's device seals only to an audience it trusts, one whose log a root it pins signed, and the
    // directory pins nothing: B pins A's fingerprint, as the two verify each other in person, then
    // seals into the vault, and A's device opens what B wrote (docs/spec/sync/keys.yaml, Trusted).
    const guest = { owner: b.user, salary: 7 };
    let invitee = "";
    let stopVault = (): void => undefined;
    await bounded(
      new Promise<void>((resolve) => {
        stopVault = b.device.watch<unknown>(
          vaultOf,
          { vault },
          (row) => {
            if (row !== null) resolve();
          },
          watchRefused,
        );
      }),
    );
    await pin(b.device, a);
    await bounded(b.device.idle());
    const inviteeUsage = await measure(async () => {
      try {
        await bounded(b.device.mutation(write, { vault, n: scale, pay: guest }));
        invitee = "written";
      } catch (error) {
        invitee = code(error);
      }
      await bounded(b.device.idle());
    });
    stopVault();
    const guestOpened =
      invitee === "written" &&
      (await bounded(
        new Promise<boolean>((resolve) => {
          new Stopper().watch((stop) =>
            a.device.watch<Secret[]>(
              list,
              { vault },
              (rows) => {
                const pay = record(rows.find((row) => row.n === scale)?.pay);
                if (pay === undefined) return;
                stop();
                resolve(pay.owner === guest.owner && pay.salary === guest.salary);
              },
              watchRefused,
            ),
          );
        }),
      ));
    const guestStored = ((await holder.query(list, { vault })) as Secret[]).find(
      (row) => row.n === scale,
    );
    const guestSealed =
      guestStored?.pay instanceof ArrayBuffer &&
      !new TextDecoder("latin1").decode(guestStored.pay).includes(b.user);
    const inviteeWrote = {
      answered: invitee,
      pushes: inviteeUsage["embedded:push"]?.calls ?? 0,
      opened: guestOpened,
      sealed: guestSealed,
    };
    if (invitee !== "written" || !guestOpened || !guestSealed)
      verdict.fail(
        `invitee: the invitee's sealed write answered ${invitee}, ${guestOpened ? "opened" : "unopened"} by the inviter, ${guestSealed ? "sealed" : "unsealed"} on the deployment`,
      );

    stage = "reopened";
    seen = "closing";
    await b.device.close();
    seen = "closed";
    const reopened = new Replica(join(stores, `sealed-${run}-b`, "store.db"), url, { recorded });
    await reopened.open(true);
    seen = "opened";
    await reopened.online(false);
    seen = "offline, authenticating";
    await bounded(new Promise<boolean>((resolve) => reopened.auth(b.provider(), resolve)));
    seen = "authenticated, querying";
    const offline = (await bounded(
      reopened.query(list, { vault }).then(
        (rows) => ({ rows: rows as Secret[] }),
        (error: unknown) => ({ rows: undefined, error: String(error).slice(0, 300) }),
      ),
    )) as { rows?: Secret[]; error?: string };
    if (offline.rows === undefined || opens(offline.rows) !== scale)
      verdict.fail(
        `reopened: the member's store offline answered ${offline.error ?? `${opens(offline.rows ?? [])} of ${scale}`}`,
      );
    await reopened.destroy();

    stage = "keys";
    seen = "reading the first device's codes";
    const stated = async (device: Replica, kind: string): Promise<Record<string, unknown>> => {
      const state = record(await bounded(device.query(keysState, {})));
      if (state?.kind !== kind)
        verdict.fail(`keys: a device read ${String(state?.kind)}, not ${kind}`);
      return state ?? {};
    };
    const shownState = await stated(a.device, "unlocked");
    const linkCode = text(shownState.link);
    const recoveryCode = text(shownState.recovery);
    if (linkCode === undefined) verdict.fail("keys: the first device shows no link code");
    if (recoveryCode === undefined) verdict.fail("keys: the first device shows no recovery code");
    const forms = (code: string | undefined): string[] =>
      code === undefined ? [] : [code, code.replaceAll("-", ""), code.toLowerCase()];
    const secrets = [...forms(linkCode), ...forms(recoveryCode)];
    const keysSent = { frames: 0, quoted: 0 };
    const taps = {
      sent: (frame: string) => {
        keysSent.frames += 1;
        if (secrets.some((secret) => frame.includes(secret))) keysSent.quoted += 1;
      },
    };
    const signedIn = async (name: string): Promise<Member> => {
      const answer: unknown = await hosted.mutation(signIn, {
        username: `sealed-${run}-a`,
        password: `sealed-${run}-password`,
      });
      const tokens = record(record(answer)?.tokens);
      const unsigned = (): never => verdict.fail(`a sign-in answered ${JSON.stringify(answer)}`);
      const device = new Replica(join(stores, `sealed-${run}-${name}`, "store.db"), url, {
        taps,
        recorded,
      });
      await device.open(true);
      const member = new Member(
        hosted,
        name,
        text(tokens?.userId) ?? unsigned(),
        text(tokens?.accessToken) ?? unsigned(),
        text(tokens?.refreshToken) ?? unsigned(),
        device,
      );
      const admitted = new Promise<boolean>((resolve) => device.auth(member.provider(), resolve));
      if (!(await bounded(admitted))) verdict.fail(`${name} was not admitted`);
      return member;
    };
    const keysUsage: Record<string, Usage> = {};
    const tally = (usage: Record<string, Usage>): void => {
      for (const [name, each] of Object.entries(usage)) {
        const into = (keysUsage[name] ??= {
          calls: 0,
          read: 0,
          written: 0,
          readBytes: 0,
          writtenBytes: 0,
        });
        into.calls += each.calls;
        into.read += each.read;
        into.written += each.written;
        into.readBytes += each.readBytes;
        into.writtenBytes += each.writtenBytes;
      }
    };
    seen = "joining by the link code";
    const joiner = await signedIn("a-joined");
    await stated(joiner.device, "locked");
    tally(
      await measure(async () => {
        await bounded(joiner.device.mutation(keysUnlock, { value: linkCode ?? "" }));
      }),
    );
    const joined = await stated(joiner.device, "unlocked");
    const keysJoined = { link: text(joined.link) !== undefined && text(joined.link) !== linkCode };
    if (!keysJoined.link) verdict.fail("keys: the joined device shows no fresh link code");
    await joiner.device.close();

    stage = "outbox";
    const marker = `outbox-${run}-secret`;
    const ledgered = `outbox-${run}-plain`;
    const folder = join(stores, `sealed-${run}-a`);
    await a.device.close();
    const offlineWriter = new Replica(join(folder, "store.db"), url, { recorded });
    await offlineWriter.open(true);
    await offlineWriter.online(false);
    await bounded(new Promise<boolean>((resolve) => offlineWriter.auth(a.provider(), resolve)));
    const held = await answered(offlineWriter, true);
    if (held.rows === undefined)
      verdict.fail(`outbox: the writer's store offline answered ${held.error ?? "no rows"}`);
    const unsent = { owner: marker, salary: 1 };
    try {
      await bounded(offlineWriter.mutation(write, { vault, n: scale, pay: unsent }));
    } catch (error) {
      verdict.fail(`outbox: the offline sealed write failed: ${code(error)}`);
    }
    await bounded(
      offlineWriter.mutation(ledger, { vault, n: scale, pay: { owner: ledgered, salary: 1 } }),
    );
    const relayed = `outbox-${run}-relayed`;
    try {
      await bounded(offlineWriter.action(relay, { vault, n: scale + 1, owner: relayed }));
    } catch (error) {
      verdict.fail(`outbox: the device action's sealed write failed: ${code(error)}`);
    }
    const ahead = await offlineWriter.ahead();
    await offlineWriter.close();
    const planted = `outbox-${run}-planted`;
    const scratch = join(folder, "scan-control");
    writeFileSync(scratch, `before ${planted} after`);
    const found = (needle: string): string[] => {
      const bytes = Buffer.from(needle);
      const files: string[] = [];
      for (const entry of readdirSync(folder, { recursive: true, withFileTypes: true })) {
        const path = join(entry.parentPath, entry.name);
        if (entry.isFile() && readFileSync(path).includes(bytes)) files.push(path);
      }
      return files;
    };
    const holds = (needle: string): boolean => found(needle).length > 0;
    if (!ahead) verdict.fail("outbox: the offline writes left nothing unsent");
    const control = found(planted);
    if (control.length !== 1 || control[0] !== scratch)
      verdict.fail(
        `outbox: the scan found the planted marker in ${control.length} files, not the scratch file alone`,
      );
    if (holds(marker)) verdict.fail("outbox: the unsent sealed write holds its plaintext");
    if (holds(relayed))
      verdict.fail("outbox: the device action's unsent sealed write holds its plaintext");
    await offlineWriter.destroy();

    stage = "keys";
    seen = "resetting by the recovery code";
    const resetter = await signedIn("a-reset");
    await stated(resetter.device, "locked");
    tally(
      await measure(async () => {
        await bounded(resetter.device.mutation(keysUnlock, { value: recoveryCode ?? "" }));
      }),
    );
    const reset = await stated(resetter.device, "unlocked");
    const keysReset = {
      recovery: text(reset.recovery) !== undefined && text(reset.recovery) !== recoveryCode,
    };
    if (!keysReset.recovery) verdict.fail("keys: the reset device shows no fresh recovery code");
    const resetLink = text(reset.link);
    if (resetLink === undefined) verdict.fail("keys: the reset device shows no link code");
    seen = "rejoining the device the reset dropped";
    const dropped = await signedIn("a-joined");
    let stopLocked = (): void => undefined;
    await bounded(
      new Promise<void>((resolve) => {
        stopLocked = dropped.device.watch<Record<string, unknown>>(
          keysState,
          {},
          (state) => {
            if (state.kind === "locked") resolve();
          },
          watchRefused,
        );
      }),
    );
    stopLocked();
    const rejoin = await measure(async () => {
      await bounded(dropped.device.mutation(keysUnlock, { value: resetLink ?? "" }));
    });
    tally(rejoin);
    await stated(dropped.device, "unlocked");
    const rejoined = Object.entries(rejoin)
      .filter(([name]) => name.endsWith("keyrings:append"))
      .reduce((calls, [, each]) => calls + each.calls, 0);
    if (rejoined !== 1)
      verdict.fail(`keys: the device the reset dropped rejoined in ${rejoined} appends, not 1`);
    await dropped.device.destroy();
    await resetter.device.destroy();
    const keysRun = Object.keys(keysUsage).filter((name) => name.startsWith("_embedded/keys"));
    if (keysSent.quoted !== 0)
      verdict.fail(`keys: ${keysSent.quoted} of ${keysSent.frames} frames sent carry a code`);
    if (keysRun.length !== 0) verdict.fail(`keys: the deployment ran ${keysRun.join(", ")}`);
    const keys = {
      sent: keysSent,
      deploymentRuns: keysRun.length,
      joined: keysJoined,
      reset: keysReset,
      rejoinAppends: rejoined,
      usage: keysUsage,
    };
    stage = "refreshed";
    await lapsed;
    const refreshed: Record<string, string> = {};
    for (const [pinner, pinned] of [
      [e, f],
      [f, e],
    ] as const) {
      try {
        await pin(pinner.device, pinned);
        refreshed[pinner.name] = "pinned";
      } catch (error) {
        refreshed[pinner.name] = code(error);
      }
    }
    if (Object.values(refreshed).some((pinned) => pinned !== "pinned"))
      verdict.fail(
        `refreshed: online, past a token's life, the pins answered ${JSON.stringify(refreshed)}`,
      );
    for (const member of verifiers) await member.device.destroy();
    for (const member of [c]) await member.device.destroy();
    await watcher.close();

    const traced = {
      codes: recorded.count([...secrets, ...forms(resetLink)]),
      plaintext: recorded.count([marker]),
      control: recorded.count(["vaults:ledger"]),
      spans: recorded.devtools.length,
      exported: recorded.exported.length,
    };
    const exposed =
      traced.codes.devtools + traced.codes.otel + traced.plaintext.devtools + traced.plaintext.otel;
    if (exposed !== 0)
      verdict.fail(`recorded: the trace holds a code or a sealed value: ${JSON.stringify(traced)}`);
    if (traced.control.devtools === 0 || traced.control.otel === 0)
      verdict.fail(`recorded: the trace names no plain call: ${JSON.stringify(traced)}`);

    const push = (usage: Record<string, Usage>): Usage | undefined => usage["embedded:push"];
    const row: Row = {
      browser: "node",
      scale,
      workload: "sealed",
      ops: scale,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      envelope,
      pending,
      usage: { created, added, sealed, plain },
      exact,
      touched,
      restarted,
      early: {
        answered: early,
        pushes: unsealed["embedded:push"]?.calls ?? 0,
        stored: earlyStored.length,
      },
      titled: {
        answered: retitledAt,
        pushes: titledUsage["embedded:push"]?.calls ?? 0,
        stored: storedMemos.length,
      },
      forwarded,
      removed,
      forged: { builders, rows: forgedRows },
      file,
      invitee: inviteeWrote,
      keys,
      refreshed,
      recorded: traced,
      perWrite: {
        sealed: push(sealed),
        plain: push(plain),
      },
      check: { pass: true },
    };
    console.log(`check sealed: ${JSON.stringify({ ...report, rows: undefined })}`);
    const written = `${out}.backend.${scale}.sealed.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(0);
  }
}

import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record, text } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { Marks } from "./marks";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Call, Delivered, Pending } from "../../../docs/spec/fields/sealed.yaml";
import type { Added, Held } from "../../../docs/spec/sync/keys.yaml";

const signUp = makeFunctionReference<"mutation">("accounts:signUpWithUsernamePassword");
const create = makeFunctionReference<"mutation">("vaults:create");
const add = makeFunctionReference<"mutation">("vaults:add");
const forge = makeFunctionReference<"mutation">("vaults:forge");
const relay = makeFunctionReference<"action">("local/vaults:relay");
const write = makeFunctionReference<"mutation">("vaults:write");
const ledger = makeFunctionReference<"mutation">("vaults:ledger");
const roster = makeFunctionReference<"query">("vaults:members");
const list = makeFunctionReference<"query">("vaults:list");
const named = makeFunctionReference<"query">("vaults:named");
const find = makeFunctionReference<"query">("_embedded/keyrings:find");

type Pay = { owner: string; salary: number };
type Secret = { _id: string; n: number; pay: unknown };
type Usage = {
  calls: number;
  read: number;
  written: number;
  readBytes: number;
  writtenBytes: number;
};

/** One Convex Auth user the check plays: its token, its user id and its device. */
class Member {
  constructor(
    readonly name: string,
    readonly user: string,
    readonly token: string,
    readonly device: Replica,
  ) {}
}

/**
 * The `sealed` product check ({@link Call}, {@link Delivered}, {@link Held}): three Convex Auth
 * users, each on a device of its own. A creates a vault (its audience keyring rooted at the
 * membership's commit), adds B (one wrap) and writes `scale` rows whose pay is
 * `e.sealed(v.object({ owner, salary }), "vault")`, and as many rows of the same pay plain:
 *
 * 1. `opened`: B's device answers every row's plaintext;
 * 2. `refused`: C, no member, is refused `EMBEDDED_PENDING`;
 * 3. `stored`: the deployment's copy of each sealed row, read by a plain Convex client, holds
 *    bytes carrying neither the owner nor the salary;
 * 4. `reopened`: B's store, closed and reopened offline, answers every row's plaintext from the
 *    keys it kept wrapped.
 *
 * 5. `outbox`: an offline sealed write left unsent, and a device action's `runMutation` of one,
 *    hold no plaintext in its store, where a plain control write's bytes are found by the same
 *    scan;
 * 6. `unsealed`: a vault's first sealed write before its keyring is rooted refuses
 *    `EMBEDDED_PENDING`, and the deployment never runs it ({@link Pending});
 * 7. `unheld`: the inviter's `add` before it holds its own membership row, which the deployment
 *    would decide, refuses `EMBEDDED_PENDING` and writes no row ({@link Added});
 * 8. `forged`: a membership row the deployment inserts itself and delivers to the inviter wraps
 *    nobody, so C, whom it names, stays refused ({@link Added}).
 *
 * Counted, from the function log: the calls, documents and bytes the sealed writes and the plain
 * ones read and wrote, and the keyring calls each step cost. Waits end on their answers;
 * `EMBEDDED_CHECKS_SETTLE_MS` bounds each as a hang guard.
 */
export class SealedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs } = this.setting;
    const verdict = new Verdict(out, scale, "sealed");
    verdict.watch();
    if (out === undefined)
      verdict.fail("the sealed check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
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

    const members: Member[] = [];
    for (const name of ["a", "b", "c"]) {
      const answer: unknown = await hosted.mutation(signUp, {
        username: `sealed-${run}-${name}`,
        password: `sealed-${run}-password`,
      });
      const tokens = record(record(answer)?.tokens);
      const unsigned = (): never => verdict.fail(`a sign-up answered ${JSON.stringify(answer)}`);
      const token = text(tokens?.accessToken) ?? unsigned();
      const user = text(tokens?.userId) ?? unsigned();
      const device = new Replica(join(stores, `sealed-${run}-${name}`, "store.db"), url);
      await device.open(true);
      const admitted = new Promise<boolean>((resolve) =>
        device.auth(() => Promise.resolve(token), resolve),
      );
      if (!(await bounded(admitted))) verdict.fail(`${name} was not admitted`);
      members.push(new Member(name, user, token, device));
    }
    const [a, b, c] = members;
    if (a === undefined || b === undefined || c === undefined) verdict.fail("too few members");
    const watcher = new ConvexClient(url);
    watcher.setAuth(() => Promise.resolve(a.token));
    const rooted = (args: Record<string, unknown>): Promise<void> =>
      bounded(
        new Promise<void>((resolve) => {
          const stop = watcher.onUpdate(find, args, (roots: unknown) => {
            if (!Array.isArray(roots) || roots.length === 0) return;
            stop();
            resolve();
          });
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

    const code = (error: unknown): string =>
      text(record(error)?.code) ??
      text(record(record(error)?.data)?.code) ??
      String(error).slice(0, 300);

    stage = "accounts";
    for (const member of members) await rooted({ user: member.user });

    stage = "create";
    let own: unknown;
    const created = await measure(async () => {
      own = await a.device.mutation(create, { run });
      await bounded(a.device.idle());
    });
    const vault =
      text(await hosted.query(named, { run })) ??
      verdict.fail("the deployment holds no vault of the run");
    await rooted({ name: { table: "vaults", row: vault } });

    stage = "unsealed";
    // A vault's first sealed write, made before the deployment filed it or rooted its keyring,
    // refuses EMBEDDED_PENDING on the device and never reaches the deployment with its plaintext.
    let early = "";
    const unsealed = await measure(async () => {
      const fresh = text(await a.device.mutation(create, { run: `${run}-early` })) ?? "";
      try {
        await a.device.mutation(write, { vault: fresh, n: 0, pay: { owner: a.user, salary: 1 } });
        early = "written";
      } catch (error) {
        early = code(error);
      }
      await bounded(a.device.idle());
    });
    if (early !== "EMBEDDED_PENDING")
      failures.push(`unsealed: the unrooted vault's sealed write answered ${early}`);
    if ((unsealed["vaults:write"]?.calls ?? 0) > 0)
      failures.push(
        `unsealed: the deployment ran vaults:write ${unsealed["vaults:write"]?.calls} times`,
      );

    stage = "unheld";
    // Before the inviter holds its own membership row, its device's `add` throws and the call is
    // the deployment's to decide; the deployment refuses it EMBEDDED_PENDING, writing no row, so
    // no deployment run chooses whom a device wraps (docs/spec/sync/keys.yaml, Added).
    const rosters = new ConvexHttpClient(url);
    rosters.setAuth(a.token);
    let unheld = "";
    try {
      await a.device.mutation(add, { vault: text(own) ?? vault, user: b.user });
      unheld = "added";
    } catch (error) {
      unheld = code(error);
    }
    await bounded(a.device.idle());
    const listed = (await rosters.query(roster, { vault })) as Array<{ user: string }>;
    if (unheld !== "EMBEDDED_PENDING")
      failures.push(`unheld: the inviter's unheld add answered ${unheld}`);
    if (listed.some((row) => row.user === b.user))
      failures.push("unheld: the refused add wrote B's membership row");

    stage = "add";
    // The inviter holds the vault's membership rows through a held query, so its own device runs
    // `add`, and its own commit owes the `Add` and B's wrap (docs/spec/sync/keys.yaml, Added).
    let stopRoster = (): void => undefined;
    const holding = bounded(
      new Promise<void>((resolve) => {
        stopRoster = a.device.watch<Array<{ user: string }>>(
          roster,
          { vault },
          (rows) => {
            if (rows.some((row) => row.user === a.user)) resolve();
          },
          () => undefined,
        );
      }),
    );
    await holding;
    const added = await measure(async () => {
      await a.device.mutation(add, { vault: text(own) ?? vault, user: b.user });
      await bounded(a.device.idle());
    });
    stage = "forged";
    // The deployment inserts C's membership itself and delivers it to the inviter, whose device
    // signs nothing for it: C stays refused below.
    const forgedSeen = bounded(
      new Promise<void>((resolve) => {
        const stop = a.device.watch<Array<{ user: string }>>(
          roster,
          { vault },
          (rows) => {
            if (!rows.some((row) => row.user === c.user)) return;
            stop();
            resolve();
          },
          () => undefined,
        );
      }),
    );
    await hosted.mutation(forge, { vault, user: c.user });
    await forgedSeen;
    await bounded(a.device.idle());
    stopRoster();

    stage = "write";
    const pays: Pay[] = Array.from({ length: scale }, (_, n) => ({
      owner: a.user,
      salary: 1000 + n,
    }));
    const sealed = await measure(async () => {
      for (const [n, pay] of pays.entries()) await a.device.mutation(write, { vault, n, pay });
      await bounded(a.device.idle());
    });
    const plain = await measure(async () => {
      for (const [n, pay] of pays.entries()) await a.device.mutation(ledger, { vault, n, pay });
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
    const pending = { member: 0 };
    /**
     * The device's watch of the vault's rows, held until the device closes so its store keeps them: its first answer of every row, or its first refusal;
     * a member's `EMBEDDED_PENDING` before its wrap lands is counted and waited past.
     */
    const answered = (
      device: Replica,
      member: boolean,
    ): Promise<{ rows?: Secret[]; error?: string }> =>
      bounded(
        new Promise((resolve) => {
          const stop = device.watch<Secret[]>(
            list,
            { vault },
            (rows) => {
              seen = `${rows.length} rows, ${opens(rows)} open`;
              if (rows.length < scale) return;
              resolve({ rows });
            },
            (error: unknown) => {
              seen = code(error) + String(error).slice(0, 160);
              if (member && code(error) === "EMBEDDED_PENDING") {
                pending.member += 1;
                return;
              }
              stop();
              resolve({ error: code(error) });
            },
          );
        }),
      );

    stage = "opened";
    const writer = await answered(a.device, true);
    if (writer.rows === undefined || opens(writer.rows) !== scale)
      failures.push(
        `opened: the writer's device answered ${writer.error ?? `${opens(writer.rows ?? [])} of ${scale}`}`,
      );
    const opened = await answered(b.device, true);
    if (opened.rows === undefined || opens(opened.rows) !== scale)
      failures.push(
        `opened: the member's device answered ${opened.error ?? `${opens(opened.rows ?? [])} of ${scale}`}`,
      );

    stage = "refused";
    const refused = await answered(c.device, false);
    if (refused.error !== "EMBEDDED_PENDING")
      failures.push(
        `refused: the non-member's device answered ${refused.error ?? `${refused.rows?.length ?? 0} rows`}`,
      );

    stage = "stored";
    const holder = new ConvexHttpClient(url);
    holder.setAuth(a.token);
    const stored = (await holder.query(list, { vault })) as Secret[];
    const leaked = stored.filter((row) => {
      if (!(row.pay instanceof ArrayBuffer)) return true;
      const bytes = new TextDecoder("latin1").decode(row.pay);
      const salary = pays[row.n]?.salary;
      return bytes.includes(a.user) || (salary !== undefined && bytes.includes(String(salary)));
    });
    if (stored.length !== scale || leaked.length > 0)
      failures.push(`stored: ${leaked.length} of ${stored.length} stored rows are no envelope`);
    const envelope = stored[0]?.pay instanceof ArrayBuffer ? stored[0].pay.byteLength : 0;

    stage = "reopened";
    await b.device.close();
    const reopened = new Replica(join(stores, `sealed-${run}-b`, "store.db"), url);
    await reopened.open(true);
    await reopened.online(false);
    await bounded(
      new Promise<boolean>((resolve) => reopened.auth(() => Promise.resolve(b.token), resolve)),
    );
    const offline = (await bounded(
      reopened.query(list, { vault }).then(
        (rows) => ({ rows: rows as Secret[] }),
        (error: unknown) => ({ rows: undefined, error: String(error).slice(0, 300) }),
      ),
    )) as { rows?: Secret[]; error?: string };
    if (offline.rows === undefined || opens(offline.rows) !== scale)
      failures.push(
        `reopened: the member's store offline answered ${offline.error ?? `${opens(offline.rows ?? [])} of ${scale}`}`,
      );
    await reopened.destroy();

    stage = "outbox";
    const marker = `outbox-${run}-secret`;
    const control = `outbox-${run}-plain`;
    const folder = join(stores, `sealed-${run}-a`);
    await a.device.close();
    const offlineWriter = new Replica(join(folder, "store.db"), url);
    await offlineWriter.open(true);
    await offlineWriter.online(false);
    await bounded(
      new Promise<boolean>((resolve) =>
        offlineWriter.auth(() => Promise.resolve(a.token), resolve),
      ),
    );
    const held = await answered(offlineWriter, true);
    if (held.rows === undefined)
      failures.push(`outbox: the writer's store offline answered ${held.error ?? "no rows"}`);
    const unsent = { owner: marker, salary: 1 };
    try {
      await bounded(offlineWriter.mutation(write, { vault, n: scale, pay: unsent }));
    } catch (error) {
      failures.push(`outbox: the offline sealed write failed: ${code(error)}`);
    }
    await bounded(
      offlineWriter.mutation(ledger, { vault, n: scale, pay: { owner: control, salary: 1 } }),
    );
    const relayed = `outbox-${run}-relayed`;
    try {
      await bounded(offlineWriter.action(relay, { vault, n: scale + 1, owner: relayed }));
    } catch (error) {
      failures.push(`outbox: the device action's sealed write failed: ${code(error)}`);
    }
    const ahead = await offlineWriter.ahead();
    await offlineWriter.close();
    const holds = (needle: string): boolean => {
      const bytes = Buffer.from(needle);
      for (const entry of readdirSync(folder, { recursive: true, withFileTypes: true }))
        if (entry.isFile() && readFileSync(join(entry.parentPath, entry.name)).includes(bytes))
          return true;
      return false;
    };
    if (!ahead) failures.push("outbox: the offline writes left nothing unsent");
    if (!holds(control)) failures.push("outbox: the scan found no plain control in the outbox");
    if (holds(marker)) failures.push("outbox: the unsent sealed write holds its plaintext");
    if (holds(relayed))
      failures.push("outbox: the device action's unsent sealed write holds its plaintext");
    await offlineWriter.destroy();
    for (const member of [c]) await member.device.destroy();
    await watcher.close();
    marks.close();

    const push = (usage: Record<string, Usage>): Usage | undefined => usage["embedded:push"];
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "sealed",
      phase: "once",
      ops: scale,
      ms: 0,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      envelope,
      pending,
      usage: { created, added, sealed, plain },
      perWrite: {
        sealed: push(sealed),
        plain: push(plain),
      },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check sealed: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check sealed: ${failure}`);
    const written = `${out}.backend.${scale}.sealed.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

import { fork } from "node:child_process";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Replica } from "./linear/replica";
import { Device } from "./device";
import { Verdict, type Row } from "./verdict";
import type { Listed, Restore } from "../../../docs/spec/mutations/revisions.yaml";
import type { Settlement } from "../../../docs/spec/errors/redaction.yaml";

/**
 * The `revisions` product check: {@link Restore} on three
 * devices, each a process of its own on the addon, against the private backend `run.ts
 * --race product` deployed the bench's application to. One note holds a text as long as the
 * scale names and a list of five items (`linear/convex/history.ts`).
 *
 * 1. `save`: the first device saves the note; every replica lists the savepoint under one `revId`.
 * 2. `edit`: every device types `operations` keystrokes, every fifth of the first's through a
 *    handler that throws a `ConvexError` on the deployment (refused, so its device archives a
 *    `rejected` revision carrying the thrown data beside its code, {@link Settlement}); the second drops the list's first item and appends another.
 * 3. `restore`: the first restores the savepoint while the second types and appends beside it.
 *    The text is the saved one plus the second's concurrent keystrokes, each of which, where the
 *    restore settles as a Head, its `displaced` or `rejected` revision holds instead; the list the saved items
 *    plus its concurrent one, the dropped item back under a fresh `_id`, and the note as the
 *    restore's run read it at head, as it stood before with those of the keystrokes that landed
 *    ahead of the restore, is kept as a `displaced` revision.
 * 4. `again`: the first restores the same savepoint, now the active revision, while the second
 *    types beside it.
 * 5. `refused`: every refused write's revision holds the row's whole after-image; the first
 *    restores the newest it archived in `edit`, the note is that after-image, and the deployment holds no `rejected`
 *    revision.
 *
 * Every device watches `history:list`, which reaches the note first, from open to close; any error
 * it answers fails the step it is reported in, since the note exists throughout
 * (docs/spec/mutations/revisions.yaml, Restore).
 *
 * After each step every device's note equals the deployment's, `_id`s included, and every device
 * lists the deployment's revisions (`revId`, origin, status and value) through `history:list`,
 * which withholds them; until it has typed, a device holds that page alone, so the edit step's
 * refused writes and every keystroke after them resolve over a page that withholds the
 * revisions. Once it has typed each device also holds `history:whole`, which returns them whole,
 * and both list the first device's own refused ones beside the deployment's ({@link Listed}). Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS`
 * and the run by `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.revisions.json` and
 * exits 1 when red.
 */
const env = process.env;
const url = env.EMBEDDED_BENCH_URL;
const scale = Number(env.EMBEDDED_LINEAR_SCALES ?? 1000);
const operations = Number(env.EMBEDDED_LINEAR_OPERATIONS ?? 200);
const out = env.EMBEDDED_LINEAR_OUT;
const stores = env.EMBEDDED_LINEAR_STORES ?? join(process.cwd(), "node_modules/.cache/replication");
const settleMs = Number(env.EMBEDDED_CHECKS_SETTLE_MS ?? 60_000);
const guardMs = Number(env.EMBEDDED_BENCH_GUARD_MS ?? 1_200_000);
if (url === undefined) throw new Error("the revisions check needs EMBEDDED_BENCH_URL");

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const append = makeFunctionReference<"mutation">("notes:append");
const flag = makeFunctionReference<"mutation">("notes:flag");
const edit = makeFunctionReference<"mutation">("notes:edit");
const list = makeFunctionReference<"query">("notes:list");
const save = makeFunctionReference<"mutation">("history:save");
const restore = makeFunctionReference<"mutation">("history:restore");
const drop = makeFunctionReference<"mutation">("history:drop");
const get = makeFunctionReference<"query">("history:get");
const whole = makeFunctionReference<"query">("notes:whole");
const revisions = makeFunctionReference<"query">("history:list");
const revised = makeFunctionReference<"query">("history:whole");

const DEVICES = 3;
/** The first marker; device d's keystroke k of step s types `MARKS + (s * DEVICES + d) * operations + k`. */
const MARKS = 0x4e00;
if (3 * DEVICES * operations > 0x9fff - MARKS)
  throw new Error("the revisions check's markers cover 20,991 keystrokes");

interface Item {
  _id: string;
  n: number;
}
interface Note {
  text: string;
  items: Item[];
  plain: string;
}
interface Entry {
  revId: string;
  origin: string;
  status: string;
  deleted: boolean;
  text: string | null;
  items: Item[] | null;
  code?: string;
  data?: unknown;
}
interface Whole {
  revId: string;
  origin: string;
  status: string;
  deleted: boolean;
  code?: string;
  data?: unknown;
  value?: { body: { text: string }; doc: { items?: Item[] } };
}
const listing = (whole: Whole[]): Entry[] =>
  whole.map(({ revId, origin, status, deleted, code, data, value }) => ({
    revId,
    origin,
    status,
    deleted,
    text: value?.body.text ?? null,
    items: value?.doc.items ?? null,
    code,
    data,
  }));

type Order =
  | { go: "save" }
  | { go: "type"; step: number; count: number; fail: boolean; back: boolean }
  | { go: "drop" }
  | { go: "append"; n: number }
  | { go: "restore"; revId: string }
  | { go: "refused"; revId: string }
  | { go: "settle" }
  | { go: "read" }
  | { go: "shut" }
  | { go: "relaunch" }
  | { go: "kept"; revId: string }
  | { go: "close" };
type Report =
  | { done: "ready" }
  | { done: "saved"; revId: string; note: Note }
  | { done: "typed"; typed: number[]; failed: number[]; errors: string[] }
  | { done: "dropped"; errors: string[] }
  | { done: "appended"; errors: string[] }
  | { done: "restored"; revId: string; note: Note | null; errors: string[] }
  | { done: "settled"; idle: boolean; fault?: string | undefined }
  | {
      done: "read";
      note: Note | null;
      revisions: Entry[];
      projected: Entry[];
      errors: string[];
    }
  | { done: "shut" }
  | { done: "relaunched" }
  | { done: "kept"; revisions: Entry[]; errors: string[] }
  | { done: "closed" }
  /** The call the device now waits on, which the parent names if the run stalls. */
  | { done: "waits"; what: string }
  /** The device could not go on: what it was doing, and why it is not replicating. */
  | { done: "failed"; error: string };

const now = () => performance.timeOrigin + performance.now();
const sorted = (_: string, held: unknown): unknown =>
  held !== null && typeof held === "object" && !Array.isArray(held)
    ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : 1)))
    : held;
const same = (a: unknown, b: unknown) => JSON.stringify(a, sorted) === JSON.stringify(b, sorted);
const marker = (ch: string) => ch.codePointAt(0)! - MARKS;

const role = env.EMBEDDED_CHECKS_DEVICE;
if (role === undefined) await parent();
else await device(Number(role));

/** One device: holds the run's note and its revisions, and answers each order. */
async function device(index: number): Promise<void> {
  process.on("disconnect", () => process.exit(1));
  const run = env.EMBEDDED_CHECKS_RUN!;
  const replica = new Replica(join(stores, `revisions-${run}-d${index}`, "store.db"), url!);
  const send = (report: Report, sent?: () => void) =>
    process.send!(report, undefined, undefined, sent);
  const me = new Device(replica, settleMs);
  me.watch();
  const awaited = <T>(what: string, call: () => Promise<T>) => {
    send({ done: "waits", what });
    return me.within(() => what, call());
  };
  await replica.open(true);
  const held = await me.within(
    () => "the run's note to land",
    replica.until<{ page: { _id: GenericId<"notes"> }[] }>(
      list,
      { run, paginationOpts: { numItems: 1, cursor: null } },
      (answer) => answer.page.length === 1,
    ),
  );
  const id = held.page[0]!._id;
  let shown = "";
  /** The note's watches, as its open page holds them, which `shut` stops. */
  const page: (() => void)[] = [];
  page.push(replica.watch<Note | null>(get, { id }, (note) => (shown = note?.text ?? "")));
  // The device holds the note's revisions as it holds its rows: through a page that reads them.
  const answered: string[] = [];
  page.push(
    replica.watch<Entry[]>(
      revisions,
      { id },
      () => {},
      (error) => void answered.push(`history:list answered ${String(error).slice(0, 200)}`),
    ),
  );
  let typed = false;
  // `get` and `list` return parts of the note: its writes run on the device only once a query
  // returns it whole (docs/spec/mutations/online.yaml, Unheld).
  page.push(replica.watch<unknown>(whole, { id }, () => {}));
  await me.within(
    () => "the note to be held whole",
    replica.until<unknown>(whole, { id }, (note) => note !== null),
  );
  await me.within(
    () => `the note's text to land (it shows ${Array.from(shown).length} of ${scale} characters)`,
    replica.until<Note | null>(
      get,
      { id },
      (note) => note !== null && Array.from(note.text).length >= scale,
    ),
  );
  let random = 7 + index * 7919;
  const pick = (bound: number) => {
    random = (random * 1103515245 + 12345) % 2147483648;
    return bound <= 0 ? 0 : random % (bound + 1);
  };
  const typeAll = async (step: number, count: number, fail: boolean, back: boolean) => {
    const typed: number[] = [];
    const failed: number[] = [];
    const errors: string[] = [];
    const pending: Promise<void>[] = [];
    let cursor = pick(Array.from(shown).length);
    for (let at = 0; at < count; at += 1) {
      await new Promise((resolve) => setTimeout(resolve, -Math.log(1 - pick(999) / 1000) * 160));
      const length = Array.from(shown).length;
      if (pick(19) === 0) cursor = pick(length);
      cursor = Math.min(cursor, length);
      const backspace = back && cursor > 0 && pick(9) === 0;
      const code = (step * DEVICES + index) * operations + at;
      const mode = fail && at % 5 === 4 && !backspace ? "fail" : "type";
      if (!backspace) (mode === "fail" ? failed : typed).push(code);
      pending.push(
        replica
          .mutation(edit, {
            id,
            pos: backspace ? cursor - 1 : cursor,
            remove: backspace ? 1 : 0,
            text: backspace ? "" : String.fromCodePoint(MARKS + code),
            mode,
          })
          .then(
            () => {},
            (error: unknown) => void errors.push(String(error).slice(0, 200)),
          ),
      );
      cursor += backspace ? -1 : 1;
    }
    await Promise.all(pending);
    return { typed, failed, errors };
  };
  const attempt = async (call: () => Promise<unknown>) => {
    try {
      await call();
      return [];
    } catch (error) {
      return [String(error).slice(0, 200)];
    }
  };
  process.on("message", (order: Order) => {
    void (async () => {
      if (order.go === "save") {
        const saved = (await awaited("history:save to resolve", () =>
          replica.mutation(save, { id }),
        )) as Note & { revId: string };
        send({
          done: "saved",
          revId: saved.revId,
          note: { text: saved.text, items: saved.items, plain: saved.plain },
        });
      } else if (order.go === "type") {
        const report = await typeAll(order.step, order.count, order.fail, order.back);
        if (!typed) page.push(replica.watch<Whole[]>(revised, { id }, () => {}));
        typed = true;
        send({ done: "typed", ...report });
      } else if (order.go === "drop") {
        send({
          done: "dropped",
          errors: await attempt(() => replica.mutation(drop, { id, at: 0 })),
        });
      } else if (order.go === "append") {
        const errors = await attempt(() => replica.mutation(append, { id, n: order.n }));
        send({ done: "appended", errors });
      } else if (order.go === "restore" || order.go === "refused") {
        const revId = order.revId;
        let note: Note | null = null;
        const errors = await attempt(async () => {
          note = (await replica.mutation(restore, { id, revId })) as Note | null;
        });
        send({
          done: "restored",
          revId,
          note,
          errors: [...errors, ...answered.splice(0)],
        });
      } else if (order.go === "settle") {
        const idle = await Promise.race([
          replica.idle().then(() => true),
          new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
        ]);
        send({ done: "settled", idle, ...(idle ? {} : { fault: me.reason }) });
      } else if (order.go === "read") {
        let note: Note | null = null;
        let listed: Entry[] = [];
        let projected: Entry[] = [];
        const errors = await attempt(async () => {
          note = (await awaited("history:get to answer", () =>
            replica.query(get, { id }),
          )) as Note | null;
          projected = (await awaited("history:list to answer", () =>
            replica.query(revisions, { id }),
          )) as Entry[];
          listed = typed
            ? listing(
                (await awaited("history:whole to answer", () =>
                  replica.query(revised, { id }),
                )) as Whole[],
              )
            : projected;
        });
        send({
          done: "read",
          note,
          revisions: listed,
          projected,
          errors: [...errors, ...answered.splice(0)],
        });
      } else if (order.go === "shut") {
        for (const stop of page.splice(0)) stop();
        send({ done: "shut" });
      } else if (order.go === "relaunch") {
        await replica.close();
        await replica.open(true);
        send({ done: "relaunched" });
      } else if (order.go === "kept") {
        // A watch opened as a screen showing the note's history alone opens it: the answer that
        // holds the other device's savepoint `revId` is one the deployment's copy landed under.
        let listed: Entry[] = [];
        const errors = await attempt(async () => {
          listed = listing(
            (await awaited(`history:whole to answer savepoint ${order.revId}`, () =>
              replica.until<Whole[]>(revised, { id }, (answer) =>
                answer.some((revision) => revision.revId === order.revId),
              ),
            )) as Whole[],
          );
        });
        send({ done: "kept", revisions: listed, errors });
      } else if (order.go === "close") {
        await replica.destroy();
        send({ done: "closed" }, () => process.exit(0));
      }
    })();
  });
  send({ done: "ready" });
}

/** Seeds the note, drives the devices through the four steps, and checks each. */
async function parent(): Promise<void> {
  const began = now();
  const stage = { at: "start" };
  const step = (at: string) => {
    stage.at = at;
    console.error(`revisions: ${at} at ${Math.round(now() - began)} ms`);
  };
  const verdict = new Verdict(out, scale, "revisions");
  verdict.watch();
  /** The reports the parent waits for, each with the devices yet to send it. */
  const pending = new Set<{ done: string; left: Set<number> }>();
  const waits: string[] = [];
  const stalled = () =>
    [...pending]
      .flatMap(({ done, left }) =>
        [...left].map(
          (index) =>
            `device ${index}'s "${done}"${waits[index] === undefined ? "" : ` (it waits on ${waits[index]})`}`,
        ),
      )
      .join("; ") || "no device report";
  const guard = setTimeout(
    () => verdict.fail(`the check stalled past its guard at ${stage.at}, waiting on ${stalled()}`),
    guardMs,
  );
  const run = crypto.randomUUID().slice(0, 8);
  const hosted = new ConvexHttpClient(url!);
  step("seed");
  const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
  for (let at = 0; at < scale; at += 50_000)
    await hosted.mutation(type, {
      id: id!,
      text: "abcdefghijklmnopqrstuvwxyz ".repeat(1852).slice(0, Math.min(50_000, scale - at)),
    });
  for (let n = 0; n < 5; n += 1) await hosted.mutation(append, { id: id!, n });
  await hosted.mutation(flag, { run });

  const script = fileURLToPath(import.meta.url);
  const reports: Report[][] = [];
  const children: ReturnType<typeof fork>[] = [];
  const reap = () => {
    for (const child of children) if (child.exitCode === null) child.kill();
  };
  process.on("exit", reap);
  for (const signal of ["SIGTERM", "SIGINT"] as const)
    process.on(signal, () => {
      console.error(`stopped at: ${stage.at}`);
      reap();
      process.exit(1);
    });
  const listeners: ((index: number, report: Report) => void)[] = [];
  for (let index = 0; index < DEVICES; index += 1) {
    reports.push([]);
    const child = fork(script, [], {
      env: { ...env, EMBEDDED_CHECKS_DEVICE: String(index), EMBEDDED_CHECKS_RUN: run },
    });
    child.on("exit", (code) => {
      if (code !== 0) verdict.fail(`device ${index} exited ${code} at ${stage.at}`);
    });
    child.on("message", (report: Report) => {
      if (report.done === "waits") {
        waits[index] = report.what;
        return;
      }
      if (report.done === "failed")
        verdict.fail(`device ${index} failed at ${stage.at}: ${report.error}`);
      reports[index]!.push(report);
      for (const listener of listeners.slice()) listener(index, report);
    });
    children.push(child);
  }
  /** The next report of kind `done` from each of `from`, each taken once. */
  const all = <K extends Report["done"]>(
    done: K,
    from: number[] = children.map((_, at) => at),
  ): Promise<Extract<Report, { done: K }>[]> =>
    new Promise((resolve) => {
      const got = new Map<number, Extract<Report, { done: K }>>();
      const wait = { done, left: new Set(from) };
      pending.add(wait);
      const take = (index: number, report: Report) => {
        if (report.done !== done || got.has(index) || !from.includes(index)) return false;
        got.set(index, report as Extract<Report, { done: K }>);
        wait.left.delete(index);
        return true;
      };
      const listener = (index: number, report: Report) => {
        if (take(index, report)) reports[index]!.splice(reports[index]!.indexOf(report), 1);
        if (got.size === from.length) {
          pending.delete(wait);
          listeners.splice(listeners.indexOf(listener), 1);
          resolve(from.map((at) => got.get(at)!));
        }
      };
      listeners.push(listener);
      for (const [index, held] of reports.entries())
        for (const report of held.slice()) listener(index, report);
    });
  const ask = <K extends Report["done"]>(order: Order, done: K, to?: number[]) => {
    const answered = all(done, to);
    for (const at of to ?? children.map((_, at) => at)) children[at]!.send(order);
    return answered;
  };
  const failures: string[] = [];
  const errors = (step: string, held: { errors: string[] }[]) => {
    for (const [index, report] of held.entries())
      if (report.errors.length > 0)
        failures.push(
          `${step}: device ${index} failed ${report.errors.length} calls: ${report.errors[0]}`,
        );
  };
  const deployed = async () => ({
    note: (await hosted.query(get, { id: id! })) as Note | null,
    revisions: (await hosted.query(revisions, { id: id! })) as Entry[],
  });
  const steps: Record<string, number> = {};
  const busy = new Set<number>();
  const apart = new Set<number>();
  let lost = 0;
  /**
   * Settles every device, then reads each until its note and its non-refused revisions equal the
   * deployment's, which is read again each round; answers what the deployment held when they did.
   */
  const agree = async (step: string) => {
    const started = now();
    const settled = await ask({ go: "settle" }, "settled");
    for (const [index, held] of settled.entries())
      if (!held.idle) {
        busy.add(index);
        failures.push(
          `${step}: device ${index} never went idle${held.fault === undefined ? "" : `: ${held.fault}`}`,
        );
      }
    let read: Extract<Report, { done: "read" }>[] = [];
    let target = await deployed();
    const shown = (listed: Entry[]) =>
      listed.map(({ revId, origin, status }) => `${origin}:${status}:${revId.slice(0, 8)}`);
    const parted = () =>
      read.flatMap((held, index) => {
        const listed = held.revisions.filter((revision) => revision.origin !== "rejected");
        return [
          ...(same(held.note, target.note) ? [] : [{ index, what: "note", detail: "" }]),
          ...(
            [
              { what: "revisions", from: listed },
              {
                what: "listed revisions",
                from: held.projected.filter((revision) => revision.origin !== "rejected"),
              },
            ] satisfies { what: string; from: Entry[] }[]
          ).flatMap(({ what, from }) =>
            same(from, target.revisions)
              ? []
              : [
                  {
                    index,
                    what,
                    detail: `: ${JSON.stringify(shown(from))} against ${JSON.stringify(shown(target.revisions))}`,
                  },
                ],
          ),
        ];
      });
    while (now() - started < settleMs) {
      read = await ask({ go: "read" }, "read");
      target = await deployed();
      if (parted().length === 0) break;
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
    errors(step, read);
    for (const { index, what, detail } of parted()) {
      apart.add(index);
      failures.push(`${step}: device ${index}'s ${what} part from the deployment's${detail}`);
    }
    steps[step] = now() - started;
    return { target, read };
  };

  step("open");
  await all("ready");
  const started = now();

  step("save");
  const [saved] = await ask({ go: "save" }, "saved", [0]);
  let { target } = await agree("save");
  const savepoint = target.revisions.find((revision) => revision.revId === saved!.revId);
  if (savepoint?.origin !== "savepoint" || !same(savepoint.text, saved!.note.text))
    failures.push("save: the deployment holds no savepoint of the note as the device saved it");

  step("edit");
  const typed = await Promise.all([
    ask({ go: "type", step: 0, count: operations, fail: true, back: true }, "typed", [0]),
    ask({ go: "type", step: 0, count: operations, fail: false, back: true }, "typed", [1]),
    ask({ go: "type", step: 0, count: operations, fail: false, back: true }, "typed", [2]),
  ]).then((held) => held.flat());
  errors("edit", typed);
  errors("edit", await ask({ go: "drop" }, "dropped", [1]));
  errors("edit", await ask({ go: "append", n: 100 }, "appended", [1]));
  ({ target } = await agree("edit"));
  const failed = typed[0]!.failed;
  const before = target.note;
  for (const code of failed)
    if (target.note?.text.includes(String.fromCodePoint(MARKS + code)))
      failures.push(`edit: refused keystroke ${code} applied`);
  const read = await ask({ go: "read" }, "read", [0]);
  const archived = read[0]!.revisions.filter((revision) => revision.origin === "rejected");
  // Each refused keystroke is in the after-image its device archived. A record that stood on a
  // refused one may settle as a Head and archive too: that is the cascade, which fails nothing.
  const images = archived.map((revision) => revision.text ?? "").join("");
  const struck = failed.filter((code) =>
    images.includes(String.fromCodePoint(MARKS + code)),
  ).length;
  if (struck !== failed.length)
    failures.push(
      `edit: ${failed.length - struck} of ${failed.length} refused keystrokes not archived`,
    );
  const cascade = archived.length - struck;
  const carried = archived.filter(
    (revision) => revision.code === "EMBEDDED_REJECTED" && same(revision.data, { refused: "fail" }),
  ).length;
  if (carried !== failed.length)
    failures.push(
      `edit: ${failed.length - carried} of ${failed.length} refused keystrokes' revisions lack their ConvexError data`,
    );

  step("restore");
  const [restored, concurrent] = await Promise.all([
    ask({ go: "restore", revId: saved!.revId }, "restored", [0]),
    ask(
      { go: "type", step: 1, count: Math.ceil(operations / 4), fail: false, back: false },
      "typed",
      [1],
    ),
  ]);
  errors("restore", restored);
  errors("restore", concurrent);
  errors("restore", await ask({ go: "append", n: 101 }, "appended", [1]));
  const after = await agree("restore");
  target = after.target;
  const extra = new Set(concurrent[0]!.typed);
  const without = (text: string | null | undefined) =>
    Array.from(text ?? "")
      .filter((ch) => !extra.has(marker(ch)))
      .join("");
  const kept = without(target.note?.text);
  if (kept !== saved!.note.text)
    failures.push("restore: the text without the concurrent keystrokes is not the saved text");
  // A restore whose frontier no kept fold reaches is a Head (revisions.yaml, Patch): what it
  // replaced is kept as its `displaced` revision and its own write as a `rejected` one, so a
  // keystroke is lost only when neither the second device's text nor such a revision holds it.
  const holding = [
    after.read[1]?.note?.text ?? "",
    ...after.read.flatMap((held) =>
      held.revisions
        .filter((revision) => revision.origin === "displaced" || revision.origin === "rejected")
        .map((revision) => revision.text ?? ""),
    ),
  ];
  lost = [...extra].filter(
    (code) => !holding.some((text) => text.includes(String.fromCodePoint(MARKS + code))),
  ).length;
  if (lost > 0) failures.push(`restore: ${lost} concurrent keystrokes lost`);
  const ns = (items: Item[] | null | undefined) =>
    (items ?? []).map((item) => item.n).sort((a, b) => a - b);
  if (!same(ns(target.note?.items), ns([...saved!.note.items, { _id: "", n: 101 }])))
    failures.push(
      `restore: items ${JSON.stringify(ns(target.note?.items))}, saved ${JSON.stringify(ns(saved!.note.items))} and 101 concurrent`,
    );
  const first = saved!.note.items.find((item) => item.n === 0);
  const back = target.note?.items.find((item) => item.n === 0);
  if (first !== undefined && back !== undefined && back._id === first._id)
    failures.push("restore: the dropped item came back under its old `_id`");
  const displaced = target.revisions.find((revision) => revision.origin === "displaced");
  if (displaced === undefined || without(displaced.text) !== before?.text)
    failures.push("restore: the note as it stood before is not kept as a displaced revision");

  step("again");
  const [again, beside] = await Promise.all([
    ask({ go: "restore", revId: saved!.revId }, "restored", [0]),
    ask(
      { go: "type", step: 2, count: Math.ceil(operations / 4), fail: false, back: false },
      "typed",
      [1],
    ),
  ]);
  errors("again", again);
  errors("again", beside);
  ({ target } = await agree("again"));

  step("refused");
  // A refused write's revision holds the row's whole after-image: every field, those its write
  // left among them.
  const partial = archived.filter((revision) => revision.text === null || revision.items === null);
  if (partial.length > 0)
    failures.push(`refused: ${partial.length} refused writes archived without every field`);
  const [refused] = await ask({ go: "refused", revId: archived[0]?.revId ?? "" }, "restored", [0]);
  errors("refused", [refused!]);
  const image = archived.find((revision) => revision.revId === refused!.revId);
  const final = await agree("refused");
  target = final.target;
  if (image === undefined) failures.push("refused: no refused write to restore");
  else {
    if (target.note?.text !== image.text)
      failures.push("refused: the note is not the refused write's after-image");
    if (
      !same(
        target.note?.items.map(({ n }) => n),
        image.items?.map(({ n }) => n),
      )
    )
      failures.push("refused: the items are not the refused write's");
  }
  if (target.revisions.some((revision) => revision.origin === "rejected"))
    failures.push("refused: the deployment holds a rejected revision");

  step("kept");
  // The refused writes stay the device's own truth once nothing holds the note: with its page
  // closed, and after a relaunch that opens only the history ({@link Kept}).
  const keeps = (revisions: Entry[]) =>
    revisions.filter(
      (revision) =>
        revision.origin === "rejected" &&
        revision.code === "EMBEDDED_REJECTED" &&
        same(revision.data, { refused: "fail" }),
    ).length;
  const showing = async (when: string) => {
    const [savepoint] = await ask({ go: "save" }, "saved", [1]);
    const [shown] = await ask({ go: "kept", revId: savepoint!.revId }, "kept", [0]);
    errors(`kept ${when}`, [shown!]);
    const count = keeps(shown!.revisions);
    if (count !== failed.length)
      failures.push(`kept: ${when}, ${count} of ${failed.length} refused writes listed`);
    return count;
  };
  await ask({ go: "shut" }, "shut", [0]);
  const closed = await showing("the page closed");
  await ask({ go: "relaunch" }, "relaunched", [0]);
  const relaunched = await showing("relaunched");
  const ended = now();

  step("close");
  await ask({ go: "close" }, "closed");

  const row: Row = {
    browser: "node",
    scale,
    workload: "revisions",
    ops: DEVICES * operations,
  };
  const report = {
    browser: "node",
    rows: [row],
    timed: [started / 1000, ended / 1000],
    check: {
      pass: failures.length === 0,
      failures,
      intended: { heads: 0, rejected: failed.length },
      happened: { heads: 0, rejected: struck },
      cascade: { count: cascade, fraction: cascade / (DEVICES * operations) },
      kept: { closed, relaunched },
      lost,
      devices: children.map((_, device) => ({
        device,
        idle: !busy.has(device),
        valuesMatch: !apart.has(device),
      })),
      revisions: target.revisions.map(({ origin, status }) => `${origin}:${status}`),
      steps,
    },
  };
  if (out !== undefined) {
    const path = `${out}.backend.${scale}.revisions.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
  }
  console.info(`check revisions: ${JSON.stringify(report.check)}`);
  clearTimeout(guard);
  process.exit(failures.length === 0 ? 0 : 1);
}

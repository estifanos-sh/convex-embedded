import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { unbase64, unbase64url } from "../src/lib/base64";
import { EmbeddedError } from "../src/lib/error";
import { record } from "../src/lib/record";
import { IndexKey } from "../src/server/key";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Written as Answered } from "../../../docs/spec/mutations/settlement.yaml";
import type { Withheld as Refused } from "../../../docs/spec/fields/disclosure.yaml";
import type { Offline } from "../../../docs/spec/mutations/online.yaml";
import type { Named, Unreturned, Upgraded } from "../../../docs/spec/queries/watches.yaml";
import type { Sealed, Stand, Unreturned as Withheld } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("titles:seed");
const seedMany = makeFunctionReference<"mutation">("titles:seedMany");
const annotate = makeFunctionReference<"mutation">("titles:annotate");
const move = makeFunctionReference<"mutation">("titles:move");
const edit = makeFunctionReference<"mutation">("titles:edit");
const caught = makeFunctionReference<"mutation">("titles:caught");
const point = makeFunctionReference<"query">("titles:one");
const ids = makeFunctionReference<"query">("titles:ids");
const shown = makeFunctionReference<"query">("titles:shown");
const open = makeFunctionReference<"query">("titles:open");
const redactions = ["tagged", "titled", "stubs", "stripped"].map((name) => ({
  name,
  reference: makeFunctionReference<"query">(`titles:${name}`),
}));

const SECRET = "alice's note body, which bob never reads";

/** The `n` of the row `titles:shown` filters out of the end of its page: no other row holds it. */
const HIDDEN = 7340033.25;

const WIRE = 64;

type Listed = { id: GenericId<"titles">; title: string }[];

interface Mover {
  answers: number;
  bytes: number;
  disclosed: number;
  dropped: number;
}

/** The span bounds received, their bytes, and the bounds and cursors naming the hidden row. */
interface Edge {
  bounds: number;
  bytes: number;
  named: number;
  cursors: number;
  answered: number;
  rows: number;
  secret: number;
}

interface Redaction {
  name: string;
  answered: boolean;
  secret: number;
  bodies: number;
  held: boolean;
}

interface Window {
  shown: number | undefined;
  answers: number;
  pending: boolean;
  held: boolean;
}

interface Written {
  secret: number;
  reverted: number;
  held: boolean;
  blind: boolean;
}

interface Wire {
  rows: number;
  frames: number;
  bytes: number;
  withheld: number;
  withheldBytes: number;
}

type Titles = { _id: GenericId<"titles">; title: string }[];

type Outcome = string;

interface Upgrade {
  held: boolean;
  reran: number;
  refused: number;
  released: boolean;
  pending: boolean;
  moved: number;
  named: Outcome;
  landed: Outcome;
  point: Outcome;
}

interface Forward {
  offline: Outcome;
  read: Outcome;
  caught: Outcome;
  sent: Outcome[];
  committed: number;
  online: Outcome;
  edited: Outcome;
  moved: number;
  title: string | undefined;
  secret: number;
  held: boolean;
}

/**
 * A mutation called while its device's deployment is out of reach ({@link Offline}): what it
 * answered while the device counted it in flight, `unanswered` for none, and the deployment's answer.
 */
class Deferred {
  /** Resolves once the device counts the call in flight, past what it counted before it. */
  readonly counted: Promise<unknown>;
  readonly answered: Promise<Outcome>;
  private ended: Outcome = "unanswered";

  constructor(device: Replica, call: Promise<unknown>) {
    const owed = device.inflight();
    this.answered = DiscloseCheck.outcome(call, "committed").then((outcome) => {
      this.ended = outcome;
      return outcome;
    });
    this.counted = Promise.race([
      this.answered,
      device.reach(({ session }) => session.inflightMutations > owed),
    ]);
  }

  /** What the call has answered by now. */
  get outcome(): Outcome {
    return this.ended;
  }
}

/**
 * The `disclose` product check ({@link Answered}), stage `mover`: Bob's device moves Alice's note
 * with `titles:move`, a blind `patch`; no push answer carries her body, and his lists keep the note
 * and end as the deployment holds them. Stage `edge` ({@link Sealed}): Bob's device holds
 * `titles:shown`, whose page ends at a row it filters out; no span bound or cursor it receives,
 * nor its page's cursors ({@link Stand}), hold that row's `n` or `_id`. Stages `redactions`,
 * `window`, `written` and `wire`: {@link Withheld}, {@link Unreturned}. Stage `upgrade`
 * ({@link Upgraded}, {@link Named}): a projecting watch reruns offline while another query returns
 * its rows whole, and keeps the deployment's answer through a local insert once that query left,
 * neither refused nor answering again. Stage `forward` ({@link Refused}, {@link Offline}): a
 * mutation naming a withheld row answers nothing offline, waiting in flight for the deployment,
 * which runs it once reached and online at once, its answers carrying nothing of the row. Writes
 * `PREFIX.backend.SCALE.disclose.json`.
 */
export class DiscloseCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "disclose");
    verdict.watch();
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const alice = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const to = `${run}:moved`;
    await alice.mutation(seed, { run, n: 0, title: "alice's note" });
    const [note] = ((await alice.query(ids, { run })) as Listed).map(({ id }) => id);
    if (note === undefined) throw new Error("disclose: the seed made no note");
    await alice.mutation(annotate, { id: note, body: SECRET });

    stage = "mover";
    const mover: Mover = { answers: 0, bytes: 0, disclosed: 0, dropped: 0 };
    const bob = new Replica(join(stores, `disclose-${run}-bob.db`), url, {
      taps: { sent: () => undefined, received: (text) => DiscloseCheck.count(text, mover) },
    });
    await bob.open(true);
    const bounded = async <T>(what: string, wait: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const answer = await Promise.race([wait.then((value) => ({ value })), late]);
      clearTimeout(timer);
      if (answer === undefined) failures.push(`${what}: no answer within ${settleMs} ms`);
      return answer?.value;
    };
    let source: Listed | undefined;
    let moved: Listed | undefined;
    let shown = false;
    const stops = [
      bob.watch<Listed>(ids, { run }, (answer) => (source = answer)),
      bob.watch<Listed>(ids, { run: to }, (answer) => {
        moved = answer;
        const holds = answer.some(({ id }) => id === note);
        if (shown && !holds) mover.dropped += 1;
        shown ||= holds;
      }),
    ];
    await bounded(
      "bob's lists",
      bob.until<Listed>(ids, { run }, (answer) => answer.some(({ id }) => id === note)),
    );
    await bounded("bob's move", bob.mutation(move, { id: note, run: to }));
    await bounded("bob idle", bob.idle());
    await bounded(
      "the moved list",
      bob.until<Listed>(ids, { run: to }, (answer) => answer.some(({ id }) => id === note)),
    );
    const hosted = {
      source: ((await alice.query(ids, { run })) as Listed).length,
      moved: ((await alice.query(ids, { run: to })) as Listed).length,
    };
    for (const stop of stops) stop();
    await bob.destroy();

    stage = "edge";
    const edge = await this.edge(run, bounded);
    stage = "redactions";
    const redacted = await this.redacted(run, bounded);
    stage = "window";
    const windowed = await this.windowed(run, bounded);
    stage = "written";
    const written = await this.written(run, bounded);
    stage = "upgrade";
    const upgraded = await this.upgraded(run, bounded);
    stage = "forward";
    const forwarded = await this.forwarded(run, bounded);
    stage = "wire";
    const wire = {
      withheld: [await this.wire(run, ids, WIRE), await this.wire(run, ids, WIRE * 10)],
      returned: [await this.wire(run, open, WIRE), await this.wire(run, open, WIRE * 10)],
    };
    const ended = performance.now();
    clearTimeout(guard);

    if (mover.answers === 0) failures.push("mover: bob's device received no push answer");
    if (mover.disclosed > 0)
      failures.push(
        `mover: bob's push answers carried ${mover.disclosed} bytes of alice's body in ${mover.bytes}`,
      );
    if (mover.dropped > 0)
      failures.push(`mover: the moved list answered ${mover.dropped} times without the note`);
    if (hosted.source !== 0 || hosted.moved !== 1)
      failures.push(
        `mover: the deployment lists ${hosted.source} notes in alice's run and ${hosted.moved} in the moved one`,
      );
    if (source?.length !== 0 || moved?.length !== 1)
      failures.push(
        `mover: bob's lists end at ${source?.length ?? "loading"} and ${moved?.length ?? "loading"}, not 0 and 1`,
      );
    if (edge.seen !== 2) failures.push(`edge: bob's page shows ${edge.seen} titles, not 2`);
    if (edge.bounds === 0) failures.push("edge: bob's device received no span bound");
    if (edge.named > 0)
      failures.push(
        `edge: ${edge.named} of ${edge.bounds} span bounds bob received name the row the page filtered out`,
      );
    if (edge.cursors > 0)
      failures.push(
        `edge: ${edge.cursors} cursors bob received name the row the page filtered out`,
      );
    if (edge.answered > 0)
      failures.push(
        `edge: ${edge.answered} cursors of bob's page name the row the page filtered out`,
      );
    if (edge.rows > 0) failures.push(`edge: bob received ${edge.rows} changes with the row's body`);
    if (edge.secret > 0) failures.push(`edge: the frames carried ${edge.secret} bytes of the body`);
    for (const { name, answered, secret, bodies, held } of redacted) {
      if (!answered) failures.push(`${name}: the query did not answer`);
      if (secret > 0) failures.push(`${name}: the frames carried ${secret} bytes of the body`);
      if (bodies > 0) failures.push(`${name}: ${bodies} changes carried the row's body`);
      if (held) failures.push(`${name}: the store holds a row no query returned whole`);
    }
    if (windowed.held) failures.push("window: the store holds the row the filter removed");
    if (windowed.shown !== 9)
      failures.push(`window: the page shows ${windowed.shown ?? "loading"} titles, not 9`);
    if (windowed.answers > 0)
      failures.push(`window: ${windowed.answers} answers offline after the local insert`);
    if (windowed.pending)
      failures.push("window: the watch was refused EMBEDDED_UNHELD after the insert");
    if (written.secret > 0)
      failures.push(`written: the frames carried ${written.secret} bytes of the body`);
    if (written.reverted > 0)
      failures.push(`written: ${written.reverted} answers restored the row bob's write edited`);
    if (written.held) failures.push("written: the row leaving bob's query stayed in the store");
    if (!written.blind) failures.push("written: the blind patch never left bob's list");
    if (!upgraded.held) failures.push("upgrade: the store never held the row returned whole");
    if (upgraded.reran === 0)
      failures.push("upgrade: the projecting watch never answered the device's edit offline");
    if (upgraded.refused > 0)
      failures.push(`upgrade: the projecting watch was refused ${upgraded.refused} times`);
    if (!upgraded.released) failures.push("upgrade: the row stayed once its query left");
    if (upgraded.pending)
      failures.push("upgrade: the projecting watch was refused once the row left");
    if (upgraded.moved > 0)
      failures.push(
        `upgrade: the projecting watch answered ${upgraded.moved} times offline once the row left`,
      );
    if (upgraded.named !== "unanswered")
      failures.push(`upgrade: a mutation naming the released row ended ${upgraded.named} offline`);
    if (upgraded.landed !== "committed")
      failures.push(`upgrade: the deployment answered that mutation ${upgraded.landed}`);
    if (upgraded.point !== "pending")
      failures.push(`upgrade: a read by id of the released row ended ${upgraded.point}`);
    for (const [name, outcome] of [
      ["blind patch", forwarded.offline],
      ["read and patch", forwarded.read],
      ["caught patch", forwarded.caught],
    ] as const)
      if (outcome !== "unanswered") failures.push(`forward: the ${name} ended ${outcome} offline`);
    if (forwarded.sent.some((outcome) => outcome !== "committed"))
      failures.push(`forward: the deployment answered the offline calls ${forwarded.sent.join()}`);
    if (forwarded.committed !== 1)
      failures.push(
        `forward: ${forwarded.committed} rows moved once the deployment was reached, not 1`,
      );
    if (forwarded.online !== "committed" || forwarded.edited !== "committed")
      failures.push(`forward: online ended ${forwarded.online} and ${forwarded.edited}`);
    if (forwarded.moved !== 1)
      failures.push(`forward: the deployment moved ${forwarded.moved} rows, not 1`);
    if (forwarded.title?.startsWith("bob's ") !== true)
      failures.push(`forward: the deployment's title is ${forwarded.title ?? "unread"}`);
    if (forwarded.secret > 0)
      failures.push(`forward: the frames carried ${forwarded.secret} bytes of the body`);
    if (forwarded.held) failures.push("forward: the store holds the row no query returned whole");
    console.log(`disclose: ${JSON.stringify({ mover, hosted, edge })}`);
    console.log(`disclose: ${JSON.stringify({ redacted, windowed, written, wire })}`);
    console.log(`disclose: ${JSON.stringify({ upgraded, forwarded })}`);

    const row: Row = {
      browser: "node",
      scale,
      workload: "disclose",
      ops: 1,
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      mover,
      hosted,
      edge,
      redacted,
      windowed,
      written,
      upgraded,
      forwarded,
      wire,
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: hosted.moved === 1 ? 0 : 1,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`disclose: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.disclose.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Bob's device holding a page of `titles:shown` over three titles, the last hidden. */
  private async edge(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Edge & { seen: number | undefined }> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:edge`;
    for (const [n, title] of [
      [0, "first"],
      [1, "second"],
      [HIDDEN, "hidden"],
    ] as const)
      await alice.mutation(seed, { run: of, n, title });
    const hidden = ((await alice.query(ids, { run: of })) as Listed).at(-1)?.id;
    if (hidden === undefined) throw new Error("disclose: the seed made no hidden note");
    await alice.mutation(annotate, { id: hidden, body: SECRET });
    const marks = [IndexKey.encode([HIDDEN]), IndexKey.encode([hidden])];
    const edge: Edge = {
      bounds: 0,
      bytes: 0,
      named: 0,
      cursors: 0,
      answered: 0,
      rows: 0,
      secret: 0,
    };
    const bob = new Replica(join(stores, `disclose-${run}-edge.db`), url, {
      taps: {
        sent: () => undefined,
        received: (text) => {
          edge.secret += (text.split(SECRET).length - 1) * SECRET.length;
          DiscloseCheck.spans(text, hidden, marks, edge);
        },
      },
    });
    await bob.open(true);
    const page = await bounded(
      "bob's page",
      bob.until<{ page: unknown[]; continueCursor: string; splitCursor?: string | null }>(
        shown,
        { run: of, paginationOpts: { numItems: 3, cursor: null } },
        (answer) => answer.page.length > 0,
      ),
    );
    await bounded("bob idle", bob.idle());
    await bob.destroy();
    for (const cursor of [page?.continueCursor, page?.splitCursor])
      if (typeof cursor === "string" && DiscloseCheck.names(cursor, hidden)) edge.answered += 1;
    return { ...edge, seen: page?.page.length };
  }

  private async redacted(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Redaction[]> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:redacted`;
    await alice.mutation(seed, { run: of, n: 0, title: "a title" });
    const [row] = ((await alice.query(ids, { run: of })) as Listed).map(({ id }) => id);
    if (row === undefined) throw new Error("disclose: the seed made no redacted row");
    await alice.mutation(annotate, { id: row, body: SECRET, tags: [] });
    const out: Redaction[] = [];
    for (const { name, reference } of redactions) {
      const seen: Redaction = { name, answered: false, secret: 0, bodies: 0, held: false };
      const device = new Replica(join(stores, `disclose-${run}-${name}.db`), url, {
        taps: {
          sent: () => undefined,
          received: (text) => {
            seen.secret += (text.split(SECRET).length - 1) * SECRET.length;
            seen.bodies += DiscloseCheck.bodies(text, row);
          },
        },
      });
      await device.open(true);
      seen.answered =
        (await bounded(
          name,
          device.hold<unknown>(reference, { run: of }, () => true),
        )) !== undefined;
      await bounded(`${name} idle`, device.idle());
      seen.held = await device.holds("titles", row);
      await device.destroy();
      out.push(seen);
    }
    return out;
  }

  private async windowed(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Window> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:window`;
    await alice.mutation(seedMany, { run: of, n: 12, title: "windowed" });
    const hidden = ((await alice.query(ids, { run: of })) as Listed)[2]?.id;
    if (hidden === undefined) throw new Error("disclose: the seed made no windowed row");
    await alice.mutation(annotate, { id: hidden, body: SECRET });
    const args = { run: of, count: 10 };
    const bob = new Replica(join(stores, `disclose-${run}-window.db`), url);
    await bob.open(true);
    const page = await bounded(
      "bob's window",
      bob.hold<Titles>(open, args, (answer) => answer.length > 0),
    );
    await bounded("bob's window idle", bob.idle());
    const held = await bob.holds("titles", hidden);
    await bob.online(false);
    const seen: Window = { shown: page?.length, answers: 0, pending: false, held };
    let inserted = false;
    let stood = (): void => undefined;
    const standing = new Promise<true>((resolve) => {
      stood = () => resolve(true);
    });
    const stop = bob.watch<Titles>(
      open,
      args,
      () => {
        stood();
        if (inserted) seen.answers += 1;
      },
      (error) => {
        if (inserted && error instanceof EmbeddedError && error.code === "EMBEDDED_UNHELD")
          seen.pending = true;
      },
    );
    await bounded("the window offline", standing);
    inserted = true;
    await bounded("bob's insert", bob.mutation(seed, { run: of, n: -1, title: "local" }));
    stop();
    await bob.destroy();
    return seen;
  }

  private async written(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Written> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:written`;
    await alice.mutation(seedMany, { run: of, n: 2, title: "written" });
    const [read, blind] = ((await alice.query(ids, { run: of })) as Listed).map(({ id }) => id);
    if (read === undefined || blind === undefined)
      throw new Error("disclose: the seed made no written rows");
    const seen: Written = { secret: 0, reverted: 0, held: false, blind: false };
    const bob = new Replica(join(stores, `disclose-${run}-written.db`), url, {
      taps: {
        sent: () => undefined,
        received: (text) => {
          seen.secret += (text.split(SECRET).length - 1) * SECRET.length;
        },
      },
    });
    await bob.open(true);
    const args = { run: of, count: 10 };
    await bounded(
      "bob's rows",
      bob.hold<Titles>(open, args, (answer) => answer.length === 2),
    );
    await bounded("bob's rows idle", bob.idle());
    await bob.online(false);
    await alice.mutation(annotate, { id: read, body: SECRET });
    await alice.mutation(annotate, { id: blind, body: SECRET });
    let edited = false;
    const stop = bob.watch<Titles>(open, args, (answer) => {
      const row = answer.find(({ _id }) => _id === read);
      if (edited && row !== undefined && !row.title.startsWith("bob's ")) seen.reverted += 1;
      seen.blind ||= edited && answer.every(({ _id }) => _id !== blind);
    });
    await bounded(
      "bob's edit",
      bob.mutation(edit, { id: read, pos: 0, remove: 0, text: "bob's " }),
    );
    await bounded("bob's move", bob.mutation(move, { id: blind, run: `${of}:moved` }));
    edited = true;
    await bob.online(true);
    await bounded(
      "bob's rows emptied",
      bob.until<Titles>(open, args, (answer) => answer.length === 0),
    );
    await bounded("bob's writes", bob.idle());
    seen.held = await bob.holds("titles", read);
    stop();
    await bob.destroy();
    return seen;
  }

  static async outcome(call: Promise<unknown>, done: Outcome): Promise<Outcome> {
    return await call.then(
      () => done,
      (error: unknown) =>
        error instanceof EmbeddedError && error.code === "EMBEDDED_UNHELD"
          ? "pending"
          : String(error).slice(0, 200),
    );
  }

  private async upgraded(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Upgrade> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:upgrade`;
    await alice.mutation(seedMany, { run: of, n: 3, title: "upgraded" });
    const [row] = ((await alice.query(ids, { run: of })) as Listed).map(({ id }) => id);
    if (row === undefined) throw new Error("disclose: the seed made no upgraded row");
    const seen: Upgrade = {
      held: false,
      reran: 0,
      refused: 0,
      released: false,
      pending: false,
      moved: 0,
      named: "unrun",
      landed: "unrun",
      point: "unrun",
    };
    const bob = new Replica(join(stores, `disclose-${run}-upgrade.db`), url);
    await bob.open(true);
    const args = { run: of, count: 10 };
    let offline = false;
    let reran = (): void => undefined;
    const rerun = new Promise<true>((resolve) => {
      reran = () => resolve(true);
    });
    let leaving = false;
    const projecting = bob.watch<Listed>(
      ids,
      { run: of },
      (answer) => {
        if (leaving) seen.moved += 1;
        if (!offline || !answer.some(({ title }) => title.startsWith("bob's "))) return;
        seen.reran += 1;
        reran();
      },
      (error) => {
        if (!(error instanceof EmbeddedError) || error.code !== "EMBEDDED_UNHELD") return;
        if (leaving) seen.pending = true;
        else if (offline) seen.refused += 1;
      },
    );
    let whole = (): void => undefined;
    const landed = new Promise<true>((resolve) => {
      whole = () => resolve(true);
    });
    const returning = bob.watch<Titles>(open, args, (answer) => {
      if (answer.length === 3) whole();
    });
    await bounded("the whole rows", landed);
    await bounded("the whole rows idle", bob.idle());
    seen.held = await bob.holds("titles", row);
    await bob.online(false);
    offline = true;
    await bounded("bob's edit", bob.mutation(edit, { id: row, pos: 0, remove: 0, text: "bob's " }));
    await bounded("the rerun", rerun);
    offline = false;
    await bob.online(true);
    await bounded("the edit's landing", bob.idle());
    returning();
    await bounded("the release", bob.idle());
    for (let tries = 0; tries < 64 && (await bob.holds("titles", row)); tries += 1)
      await new Promise((resolve) => setTimeout(resolve, 50));
    seen.released = !(await bob.holds("titles", row));
    await bob.online(false);
    leaving = true;
    await bounded("bob's insert", bob.mutation(seed, { run: of, n: -1, title: "local" }));
    const naming = new Deferred(bob, bob.mutation(move, { id: row, run: `${of}:moved` }));
    seen.point = await DiscloseCheck.outcome(bob.query(point, { id: row }), "answered");
    await bounded("the naming call in flight", naming.counted);
    seen.named = naming.outcome;
    projecting();
    await bob.online(true);
    seen.landed = (await bounded("the naming call's answer", naming.answered)) ?? "unanswered";
    await bob.destroy();
    return seen;
  }

  private async forwarded(
    run: string,
    bounded: <T>(what: string, wait: Promise<T>) => Promise<T | undefined>,
  ): Promise<Forward> {
    const { url, stores } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:forward`;
    const to = `${of}:moved`;
    await alice.mutation(seedMany, { run: of, n: 2, title: "forwarded" });
    const [moved, edited] = ((await alice.query(ids, { run: of })) as Listed).map(({ id }) => id);
    if (moved === undefined || edited === undefined)
      throw new Error("disclose: the seed made no forwarded rows");
    await alice.mutation(annotate, { id: moved, body: SECRET });
    await alice.mutation(annotate, { id: edited, body: SECRET });
    let secret = 0;
    const bob = new Replica(join(stores, `disclose-${run}-forward.db`), url, {
      taps: {
        sent: () => undefined,
        received: (text) => {
          secret += (text.split(SECRET).length - 1) * SECRET.length;
        },
      },
    });
    await bob.open(true);
    await bounded(
      "bob's ids",
      bob.hold<Listed>(ids, { run: of }, (answer) => answer.length === 2),
    );
    await bounded("bob's ids idle", bob.idle());
    await bob.online(false);
    const calls: Deferred[] = [];
    for (const call of [
      () => bob.mutation(move, { id: moved, run: to }),
      () => bob.mutation(edit, { id: edited, pos: 0, remove: 0, text: "offline " }),
      () => bob.mutation(caught, { id: moved, run: to }),
    ]) {
      const deferred = new Deferred(bob, call());
      await bounded("an offline call in flight", deferred.counted);
      calls.push(deferred);
    }
    const [blind, read, held] = calls.map((deferred) => deferred.outcome);
    await bob.online(true);
    const sent: Outcome[] = [];
    for (const deferred of calls)
      sent.push((await bounded("the deployment's answer", deferred.answered)) ?? "unanswered");
    await bounded("bob's reconnect", bob.idle());
    const committed = ((await alice.query(ids, { run: to })) as Listed).length;
    const online = await DiscloseCheck.outcome(
      bob.mutation(move, { id: moved, run: to }),
      "committed",
    );
    const answered = await DiscloseCheck.outcome(
      bob.mutation(edit, { id: edited, pos: 0, remove: 0, text: "bob's " }),
      "committed",
    );
    await bounded("bob's forwards", bob.idle());
    const titles = (await alice.query(ids, { run: of })) as Listed;
    const seen: Forward = {
      offline: blind ?? "unrun",
      read: read ?? "unrun",
      caught: held ?? "unrun",
      sent,
      committed,
      online,
      edited: answered,
      moved: ((await alice.query(ids, { run: to })) as Listed).length,
      title: titles.find(({ id }) => id === edited)?.title,
      secret,
      held: await bob.holds("titles", edited),
    };
    await bob.destroy();
    return seen;
  }

  private async wire(run: string, reference: typeof ids, rows: number): Promise<Wire | undefined> {
    const { url, stores, settleMs } = this.setting;
    const alice = new ConvexHttpClient(url);
    const of = `${run}:wire:${reference === ids ? "ids" : "open"}:${rows}`;
    for (let from = 0; from < rows; from += WIRE)
      await alice.mutation(seedMany, { run: of, n: WIRE, title: "wire", from });
    const seen: Wire = { rows, frames: 0, bytes: 0, withheld: 0, withheldBytes: 0 };
    const device = new Replica(join(stores, `disclose-${run}-wire-${of.length}-${rows}.db`), url, {
      taps: {
        sent: () => undefined,
        received: (text) => {
          seen.frames += 1;
          seen.bytes += text.length;
          DiscloseCheck.withheld(JSON.parse(text), seen);
        },
      },
    });
    await device.open(true);
    const held = await Promise.race([
      device.hold<unknown[]>(
        reference,
        reference === ids ? { run: of } : { run: of, count: rows },
        (answer) => answer.length === rows,
      ),
      new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
    ]);
    await device.destroy();
    return held === undefined ? undefined : seen;
  }

  private static withheld(value: unknown, seen: Wire): void {
    if (Array.isArray(value)) {
      for (const item of value) DiscloseCheck.withheld(item, seen);
      return;
    }
    const fields = record(value);
    if (fields === undefined) return;
    if (DiscloseCheck.stub(fields)) {
      seen.withheld += 1;
      seen.withheldBytes += JSON.stringify(fields).length;
      return;
    }
    for (const field of Object.values(fields)) DiscloseCheck.withheld(field, seen);
  }

  /** {@link Unreturned}: a withheld change names its table and id alone. */
  private static stub(fields: Record<string, unknown>): boolean {
    return (
      Object.keys(fields).length === 2 &&
      typeof fields.table === "string" &&
      typeof fields.rowId === "string"
    );
  }

  private static bodies(text: string, id: string): number {
    let count = 0;
    const visit = (value: unknown): void => {
      if (Array.isArray(value)) {
        for (const item of value) visit(item);
        return;
      }
      const fields = record(value);
      if (fields === undefined) return;
      if (fields.rowId === id && !DiscloseCheck.stub(fields)) count += 1;
      for (const field of Object.values(fields)) visit(field);
    };
    visit(JSON.parse(text));
    return count;
  }

  /** Counts the span bounds and cursors frame `text` carries, and those naming the hidden row. */
  private static spans(
    text: string,
    hidden: string,
    marks: readonly Uint8Array[],
    edge: Edge,
  ): void {
    const visit = (value: unknown): void => {
      if (Array.isArray(value)) {
        for (const item of value) visit(item);
        return;
      }
      const fields = record(value);
      if (fields === undefined) return;
      for (const [key, field] of Object.entries(fields)) {
        const bytes = record(field)?.$bytes;
        if ((key === "lo" || key === "hi" || key === "edge") && typeof bytes === "string") {
          const bound = unbase64(bytes);
          edge.bounds += 1;
          edge.bytes += bound.length;
          if (marks.some((mark) => DiscloseCheck.holds(bound, mark))) edge.named += 1;
        } else if (
          (key === "cursor" ||
            key === "endCursor" ||
            key === "continueCursor" ||
            key === "splitCursor") &&
          typeof field === "string" &&
          field.includes(hidden)
        )
          edge.cursors += 1;
        else if (key === "rowId" && field === hidden) {
          if (!DiscloseCheck.stub(fields)) edge.rows += 1;
        } else visit(field);
      }
    };
    visit(JSON.parse(text));
  }

  private static names(cursor: string, hidden: string): boolean {
    const text = unbase64url(cursor);
    return text.includes(hidden) || text.includes(String(HIDDEN));
  }

  private static holds(bytes: Uint8Array, mark: Uint8Array): boolean {
    for (let at = 0; at + mark.length <= bytes.length; at += 1)
      if (mark.every((byte, offset) => bytes[at + offset] === byte)) return true;
    return false;
  }

  private static count(text: string, mover: Mover): void {
    if (record(JSON.parse(text))?.type !== "MutationResponse") return;
    mover.answers += 1;
    mover.bytes += text.length;
    mover.disclosed += (text.split(SECRET).length - 1) * SECRET.length;
  }
}

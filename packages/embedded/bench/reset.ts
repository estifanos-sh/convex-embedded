import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { CURRENT_WIRE_CONTRACT_ID } from "../src/contract/wire";
import { record, text } from "../src/lib/record";
import { Replica } from "./linear/replica";
import type { Instruments } from "./linear/threaded";
import { FOREIGN } from "./linear/tamper";
import { Marks } from "./marks";
import { Paced } from "./paced";
import type { Venue } from "./search";
import { Verdict, type Row as Measured } from "./verdict";
import type {
  Begin,
  Cleared,
  Cost,
  Ended,
  Hosted,
  Identity,
  Ids,
  Unanswered,
  Restamped,
  Slices,
  Unreached,
} from "../../../docs/spec/sync/reset.md";
import type { Owed, Watch } from "../../../docs/spec/sync/pages.yaml";
import type { Device } from "../../../docs/spec/fields/base.yaml";

const seed = makeFunctionReference<"mutation">("resets:seed");
const edit = makeFunctionReference<"mutation">("resets:edit");
const markRich = makeFunctionReference<"mutation">("resets:mark");
const rows = makeFunctionReference<"query">("resets:rows");
const whole = makeFunctionReference<"query">("resets:whole");
const texts = makeFunctionReference<"query">("resets:texts");
const tie = makeFunctionReference<"mutation">("ties:insert");
const ties = makeFunctionReference<"query">("ties:page");
const standing = makeFunctionReference<"query">("sequencer:standing");
const titleSeed = makeFunctionReference<"mutation">("titles:seed");
const titleSearch = makeFunctionReference<"query">("titles:search");
const titleIds = makeFunctionReference<"query">("titles:ids");
const blocks = makeFunctionReference<"mutation">("resets:blocks");
const rejected = makeFunctionReference<"query">("resets:rejected");
const append = makeFunctionReference<"mutation">("resets:append");
const touch = makeFunctionReference<"mutation">("resets:touch");
const items = makeFunctionReference<"query">("resets:items");
const sizes = makeFunctionReference<"query">("resets:sizes");
const keptBy = makeFunctionReference<"query">("sequencer:kept");
const plainRows = makeFunctionReference<"query">("controls:kinds");
const nest = makeFunctionReference<"mutation">("resets:nest");
const move = makeFunctionReference<"mutation">("resets:move");
const link = makeFunctionReference<"mutation">("resets:link");
const put = makeFunctionReference<"mutation">("resets:put");
const remove = makeFunctionReference<"mutation">("resets:remove");

/** The rows of every kind a device writes and the check compares. */
const ROWS = 3;
/** The list a device opened mid-reset pages through: three pages of `LISTED_PAGE` rows. */
const LISTED = 24;
const LISTED_PAGE = 8;
/** The searched rows behind the page a device opens mid-reset, written `TAILED_WRITES` at a time. */
const TAILED = 768;
const TAILED_WRITES = 64;
/** What the bulk rows' started texts weigh together: past what a slice reads (16 MiB). */
const BULK_BYTES = 24 << 20;
const WORD = "zebra";
/** The items the long list holds: past what one record's commands place, and past 2,000. */
const LONG = 2048;
/** The blocks of the long row's page, every other one's text empty, in two writes. */
const BLOCKS = 300;
/** A chunk of the big text: 86,000 three-byte characters, about a quarter of a document. */
const CHUNK = "\u20ac".repeat(86_000);
/** The big text's chunks: about 1 MiB of UTF-8 together. */
const CHUNKS = 4;

type Json = Record<string, unknown>;
/** A row of `run` as `resets:sizes` measures it. */
interface Sized {
  id: string;
  text: number;
  ends: string;
  list: number;
  count: number;
  set: number[];
  nested: unknown;
  page: unknown;
}

interface Listed {
  page: string[];
}

interface Kinds {
  run: string;
  text: string;
  rich: { text: string; marks: { from: number; to: number; key: string; value: unknown }[] };
  count: number;
  set: number[];
  map: Json;
  list: { n: number; v: number }[];
  tree: unknown[];
}

type Counts = Record<(typeof COUNTED)[number], number>;

const COUNTED = [
  "databaseQueries",
  "documentsRead",
  "bytesRead",
  "documentsWritten",
  "bytesWritten",
] as const;

interface Step {
  step: string;
  count: number;
  admitted: Counts;
  spent: Counts;
  largest: Counts;
  most: Counts;
  least: Partial<Counts>;
  over: number;
  first: unknown;
  changes: number;
  runs: number;
  work: number;
  heaviest: number;
}

interface Spent {
  documentsRead: number;
  bytesRead: number;
  documentsWritten: number;
}

/** One slice of a reset, as the function log reports its execution. */
interface Slice {
  documentsRead: number;
  bytesRead: number;
  documentsWritten: number;
  bytesWritten: number;
  ms: number;
  userMs: number;
  /** Past Convex's time limit: the device's next identity read revives the reset once for it. */
  failed: boolean;
  steps: Step[];
}

/** What one device's session sent: its identity reads and the resets it began. */
class Sent {
  identities = 0;
  resets = 0;

  readonly tap = (frame: string): void => {
    const parsed = record(JSON.parse(frame));
    if (parsed?.type === "ModifyQuerySet" && Array.isArray(parsed.modifications)) {
      for (const change of parsed.modifications) {
        const fields = record(change);
        if (fields?.type !== "Add" || fields.udfPath !== "embedded:pull") continue;
        if (Sent.#kind(fields.args) === "identity") this.identities += 1;
      }
    }
    if (parsed?.type === "Mutation" && parsed.udfPath === "embedded:push")
      if (Sent.#kind(parsed.args) === "reset") this.resets += 1;
  };

  static #kind(args: unknown): unknown {
    const [first] = Array.isArray(args) ? args : [];
    return record(record(first)?.request)?.kind;
  }
}

/**
 * The `embedded:pull` opens and re-runs a device's session sent, how many of their answers a reset
 * refused, and the pages of each that it did not, in answer order.
 */
class Reads {
  readonly pages: number[] = [];
  asked = 0;
  refused = 0;
  readonly #reads = new Set<unknown>();

  readonly sent = (frame: string): void => {
    const parsed = record(JSON.parse(frame));
    if (parsed?.type !== "ModifyQuerySet" || !Array.isArray(parsed.modifications)) return;
    for (const change of parsed.modifications) {
      const added = record(change);
      if (added?.type !== "Add" || added.udfPath !== "embedded:pull") continue;
      const [first] = Array.isArray(added.args) ? added.args : [];
      const kind = record(record(first)?.request)?.kind;
      if (kind !== "open" && kind !== "rerun") continue;
      this.#reads.add(added.queryId);
      this.asked += 1;
    }
  };

  readonly received = (frame: string): void => {
    const parsed = record(JSON.parse(frame));
    if (parsed?.type !== "Transition" || !Array.isArray(parsed.modifications)) return;
    for (const change of parsed.modifications) {
      const updated = record(change);
      if (updated?.type !== "QueryUpdated" || !this.#reads.has(updated.queryId)) continue;
      const pages = record(updated.value)?.pages;
      if (!Array.isArray(pages)) continue;
      if (pages.some((page) => record(page)?.refused !== undefined)) this.refused += 1;
      else this.pages.push(pages.length);
    }
  };
}

/**
 * The `reset` product check: {@link Begin}, {@link Slices}, {@link Ids}, {@link Ended}, {@link Cleared},
 * {@link Hosted}, {@link Unreached}, Principles 1, 3, 4, 5 and 8. A device writes rows of every kind (a text, a count, a set, a map, a list and a tree,
 * and a searched title), the deployment writes bulk texts past what one slice of the reset reads,
 * and then the component's stamp names another wire contract (`convex import` of the `contracts`
 * table, as an operator would write it): what a release that rotates the contract leaves.
 *
 * 1. `detect`: the deployment still serves the state it holds; a fresh device's identity read
 *    answers `resetting`, it begins the reset once and reads its identity once, holding that read
 *    until the reset ends; the reset runs in slices (counted from the function log) to the stamp;
 *    hosted reads answer at a plain query's documents and hosted writes land throughout, a
 *    refusal never; the device answers only the values before the reset: the app's rows, their plain
 *    columns and every collaborative field's value stand, and the search finds the title again; a
 *    write after it lands on that value, and another fresh device converges on it. Each refusal of the device's own
 *    round trips reaches it only after the identity answer that the reset ended (`Tamper.late`),
 *    an order Convex may send them in: the device reads its identity once more for them, and
 *    none is left held. A device opened while the reset runs pages through a list three pages
 *    long: its page, refused meanwhile, loads with no error and is read no further ({@link Unanswered}),
 *    and the deployment's run of its standing read at the reset's end answers it, in at most one
 *    re-run holding that one page ({@link Owed}). Another opens a searched page of 12 runs, one a call: its re-runs after the
 *    reset each leave a pending tail it watches ({@link Watch}), and it loads with no error and
 *    answers every row.
 * 2. `held`: the stamp says a reset runs and no slice is scheduled: a hosted query answers, a
 *    hosted mutation lands and revives nothing, and the next device's reset schedules the slice
 *    again, which runs it to the end; a write that device makes before it ends lands after.
 * 3. `standing`: a device whose identity read answered `current` stays open while the operator's
 *    stamp says a reset runs again: its identity read, kept subscribed, answers the reset begun
 *    ({@link Identity}), and it revives the reset and its write lands after; it reads its identity
 *    once more only where its write's refusal reaches it before that answer ({@link Restamped}).
 * 4. `deployed`: a device reads the deployment mismatched, built against a contract it does not
 *    speak, until a deploy of its own contract answers its identity read `resetting`: it begins
 *    the reset once, reading nothing more and writing nothing, and the reset runs to the stamp.
 * 5. `unreached`: with no device, a hosted read answers at a plain query's documents and a hosted
 *    write begins the reset, which runs to the stamp; a device arriving after it writes on it.
 *
 * Between them, `survivor`: a device offline across a reset writes on a list item read before it;
 * the write replays on the restored list, whose ids were minted again, and is kept as one rejected
 * revision. The device's insert leaves the list unstarted, its items read with no `_id` on either
 * side ({@link Device}), so a hosted write of the row's `nested` starts it and the item is read
 * once the device holds the started head's `_id`s.
 */
export class ResetCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reset");
    verdict.watch();
    let phase = "seed";
    let diagnose = (): string => "";
    const guard = setTimeout(
      () => verdict.fail(`the reset check stalled past its guard at ${phase}${diagnose()}`),
      guardMs,
    );
    if (out === undefined) verdict.fail("the reset check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    await ResetCheck.fresh();
    const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
    const failures: string[] = [];
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const device = (name: string, instruments: Instruments = {}) =>
      new Replica(join(stores, `reset-${name}-${run}.db`), url, instruments);

    phase = "bare";
    const bare = `${run}:bare`;
    await hosted.mutation(seed, { run: bare, n: 0, text: WORD });
    const bareStanding = await hosted.query(standing, {});
    const bareRows = (await hosted.query(rows, { run: bare })) as Kinds[];
    const barePage = (await hosted.query(texts, {
      run: bare,
      paginationOpts: { numItems: LISTED_PAGE, cursor: null },
    })) as Listed;

    phase = "seed";
    const writer = device("writer");
    await writer.open(true);
    for (let n = 0; n < ROWS; n += 1) await writer.mutation(seed, { run, n, text: `${WORD} ${n}` });
    await writer.until<Kinds[]>(rows, { run }, (answer) => answer.length === ROWS);
    const written = `${run}:written`;
    for (let n = 0; n < ROWS; n += 1)
      await writer.mutation(seed, { run: written, n, text: `${WORD} ${n}` });
    await writer.mutation(markRich, { run, n: 0 });
    await writer.mutation(titleSeed, { run, n: 0, title: `${WORD} crossing` });
    await writer.until<Kinds[]>(rows, { run }, (answer) => answer.length === ROWS);
    await writer.idle();
    const size = Math.min(1 << 20, Math.ceil(BULK_BYTES / scale));
    for (let n = 0; n < scale; n += 1)
      await writer.mutation(seed, { run: `${run}:bulk:${n}`, n, text: "x".repeat(size) });
    // An insert starts no field (fields/log.yaml, Born): each bulk text's first later write starts
    // it, so its state holds the text for the reset to clear.
    for (let n = 0; n < scale; n += 1)
      await writer.mutation(edit, { run: `${run}:bulk:${n}`, suffix: "y" });
    await writer.idle();
    // The bulk rows' 24 MiB, a rich text's log and pages beside it (fields/log.yaml, Spelled),
    // pass what a cloud deployment writes in a second: the seeds after them wait out its limit.
    const paced = new Paced(hosted);
    const long = `${run}:long`;
    await paced.mutation(seed, { run: long, n: 0, text: "long", items: LONG });
    for (let from = 0; from < 2 * BLOCKS; from += BLOCKS)
      await paced.mutation(blocks, { run: long, n: 0, from, count: BLOCKS });
    const big = `${run}:big`;
    await paced.mutation(seed, { run: big, n: 0, text: "" });
    for (let n = 0; n < CHUNKS; n += 1)
      await paced.mutation(append, { run: big, n: 0, text: CHUNK });
    const measured = async (): Promise<Sized[][]> =>
      (await Promise.all([long, big].map((at) => hosted.query(sizes, { run: at })))) as Sized[][];
    const sizedBefore = await measured();
    const longId = sizedBefore[0]?.[0]?.id ?? "";
    const bigId = sizedBefore[1]?.[0]?.id ?? "";
    const refs = [
      Lineage.ref("kinds", longId, "nested"),
      Lineage.ref("kinds", bigId, "text"),
      Lineage.ref("kinds", longId, "page"),
    ];
    const leftover = async (): Promise<string[]> =>
      ((await Promise.all(refs.map((field) => hosted.query(keptBy, { field })))) as string[][])
        .flat()
        .filter((table) => table === "kept");
    const before = (await hosted.query(rows, { run })) as Kinds[];
    const searchedBefore = ((await hosted.query(titleSearch, { run, query: WORD })) as Json[])
      .length;
    const standingBefore = await hosted.query(standing, {});
    await writer.close();
    const listed = `${run}:listed`;
    for (let n = 0; n < LISTED; n += 1)
      await paced.mutation(seed, { run: listed, n, text: `${WORD} ${n}` });
    const tailed = `${run}:tailed`;
    for (let from = 0; from < TAILED; from += TAILED_WRITES)
      await Promise.all(
        Array.from({ length: TAILED_WRITES }, (_, at) =>
          paced.mutation(tie, {
            run: tailed,
            n: from + at,
            text: `${WORD} ${from + at}`,
            tag: "",
          }),
        ),
      );

    phase = "detect";
    const since = await marks.fence(hosted);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const standingStale = await hosted.query(standing, {});
    const settled = async (read: Promise<unknown>): Promise<unknown> =>
      await read.catch((error: unknown) => ResetCheck.code(error));
    const staleRead = await settled(hosted.query(rows, { run }));
    const stalePage = await settled(
      hosted.query(texts, { run: listed, paginationOpts: { numItems: LISTED_PAGE, cursor: null } }),
    );
    const inserted = `${run}:inserted`;
    const staleInsert = await settled(hosted.mutation(seed, { run: inserted, n: 0, text: WORD }));
    const standingRead = await hosted.query(standing, {});
    const seen: unknown[] = [];
    const unwatch = live.onUpdate(
      rows,
      { run },
      (answer) => seen.push(answer),
      (error) => seen.push(ResetCheck.code(error)),
    );
    const current = ResetCheck.current(live);
    const resetting = ResetCheck.resetting(live);
    const sent = new Sent();
    const reader = device("reader", { taps: { sent: sent.tap }, late: true });
    const firsts: Kinds[][] = [];
    await reader.open(true);
    reader.watch(whole, { run }, () => undefined);
    const stopFirst = reader.watch<Kinds[]>(rows, { run }, (answer) => firsts.push(answer));
    phase = "midway";
    await resetting;
    const runningSince = await marks.fence(hosted);
    const runningReads = Promise.all([
      settled(hosted.query(whole, { run })),
      settled(hosted.query(plainRows, { run })),
    ]);
    const runningWrites = Promise.all([
      settled(hosted.mutation(edit, { run: written, suffix: "!" })),
      settled(hosted.mutation(nest, { run: `${run}:bare`, suffix: "!" })),
      settled(hosted.mutation(put, { run: written, n: 1, set: [7] })),
      settled(hosted.mutation(link, { run: inserted })),
    ]);
    const midwaySent = new Sent();
    const midwayReads = new Reads();
    const opener = device("midway", {
      taps: {
        sent: (frame) => {
          midwaySent.tap(frame);
          midwayReads.sent(frame);
        },
        received: midwayReads.received,
      },
    });
    const page = { run: listed, paginationOpts: { numItems: LISTED_PAGE, cursor: null } };
    await opener.open(true);
    const midwayErrors: string[] = [];
    const stopMidway = opener.watch<Listed>(
      texts,
      page,
      () => undefined,
      (error) => midwayErrors.push(ResetCheck.code(error)),
    );
    const tailReads = new Reads();
    const tailer = device("tailer", {
      taps: { sent: tailReads.sent, received: tailReads.received },
    });
    const tail = { run: tailed, query: WORD, paginationOpts: { numItems: TAILED, cursor: null } };
    await tailer.open(true);
    const tailErrors: string[] = [];
    const stopTail = tailer.watch<{ page: number[] }>(
      ties,
      tail,
      () => undefined,
      (error) => tailErrors.push(ResetCheck.code(error)),
    );
    const [runningWhole, runningPlain] = await runningReads;
    const runningWrote = await runningWrites;
    const runningMoved = await settled(hosted.mutation(move, { run: bare, to: `${bare}:moved` }));
    const runningRemoved = await settled(hosted.mutation(remove, { run: written, n: ROWS - 1 }));
    const midwayOpen = (await hosted.query(standing, {})) !== "current";
    await current;
    const midwayCurrent = performance.now();
    const tailHeldCurrent = tailReads.pages.length;
    phase = "midway answer";
    diagnose = () =>
      `: the device opened mid-reset sent ${midwaySent.identities} identity reads and ${midwayReads.asked} page reads, and is ${JSON.stringify(opener.state())}`;
    const midwayAnswer = await opener.until<Listed>(
      texts,
      page,
      (answer) => answer.page.length === LISTED_PAGE,
    );
    const midwayMs = Math.round(performance.now() - midwayCurrent);
    stopMidway();
    await opener.idle();
    phase = "tail answer";
    diagnose = () =>
      `: the device holding a tailed page held ${tailHeldCurrent} pages as the reset ended and ${tailReads.pages.length} since, and is ${JSON.stringify(tailer.state())}`;
    const tailAnswer = await tailer.until<{ page: number[] }>(
      ties,
      tail,
      (answer) => answer.page.length === TAILED,
    );
    const tailMs = Math.round(performance.now() - midwayCurrent);
    stopTail();
    await tailer.destroy();
    const midwayed = {
      opened: midwayOpen,
      ms: midwayMs,
      identities: midwaySent.identities,
      resets: midwaySent.resets,
      held: midwayReads.pages,
      asked: midwayReads.asked,
      refused: midwayReads.refused,
      errors: midwayErrors.length,
      answered: midwayAnswer.page.length,
      tail: {
        ms: tailMs,
        errors: tailErrors.length,
        answered: tailAnswer.page.length,
        holds: [tailHeldCurrent, tailReads.pages.length],
        asked: tailReads.asked,
        refused: tailReads.refused,
      },
    };
    await opener.destroy();
    phase = "reset";
    diagnose = () =>
      `: the device ${JSON.stringify(reader.state())} answered ${JSON.stringify(firsts)}`;
    const after = await reader.until<Kinds[]>(rows, { run }, (answer) => answer.length === ROWS);
    unwatch();
    const detectLate = await reader.tamper(null);
    const afterHosted = (await hosted.query(rows, { run })) as Kinds[];
    const searchedAfter = ((await hosted.query(titleSearch, { run, query: WORD })) as Json[])
      .length;
    const titles = (await hosted.query(titleIds, { run })) as { title: string }[];
    const sizedAfter = await measured();
    const keptAfter = await leftover();
    const detectSent = { identities: sent.identities, resets: sent.resets };
    // The device's watch holds the rows its edit runs on locally.
    const answered = firsts.slice();
    await reader.idle();
    await reader.mutation(edit, { run, suffix: "!" });
    await reader.idle();
    phase = "edit";
    const local: unknown[] = [];
    const stopLocal = reader.watch(rows, { run }, (answer) => local.push(answer));
    stopFirst();
    diagnose = () =>
      `: the device ${JSON.stringify(reader.state())} read ${JSON.stringify(local.map((answer) => JSON.stringify(answer).slice(0, 60)))}`;
    const edited = await ResetCheck.landed(live, run);
    stopLocal();
    phase = "converge";
    const late = device("late");
    await late.open(true);
    const converged = await late.until<Kinds[]>(
      rows,
      { run },
      (answer) => JSON.stringify(answer) === JSON.stringify(edited),
    );
    await late.destroy();
    phase = "slices";
    diagnose = () => "";
    const detected = await ResetCheck.slices(marks, since, hosted);
    const runningSpent = {
      whole: ResetCheck.spent(marks, runningSince, "resets:whole"),
      plain: ResetCheck.spent(marks, runningSince, "controls:kinds"),
      edit: ResetCheck.spent(marks, runningSince, "resets:edit"),
    };
    phase = "written";
    const writtenAfter = (await hosted.query(rows, { run: written })) as Kinds[];
    const nestedAfter = (await hosted.query(rows, { run: `${bare}:moved` })) as Kinds[];
    const linkedAfter = (await hosted.query(whole, { run: inserted })) as {
      nested: { ids?: string[] };
    }[];
    const arrival = device("arrival");
    await arrival.open(true);
    const arrivalRead = await arrival.until<Kinds[]>(
      rows,
      { run: written },
      (answer) => answer.length === ROWS - 1,
    );
    await arrival.mutation(edit, { run: written, suffix: "+" });
    await arrival.idle();
    await arrival.destroy();
    const writtenOn = (await hosted.query(rows, { run: written })) as Kinds[];

    await reader.idle();
    await reader.destroy();

    phase = "rotation";
    const rotationSince = await marks.fence(hosted);
    const rotated = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const rotator = device("rotator");
    await rotator.open(true);
    await rotated;
    await rotator.idle();
    await rotator.destroy();
    const rotationRows = (await hosted.query(rows, { run })) as Kinds[];
    const rotationSized = await measured();
    const rotationKept = await leftover();
    const rotationSlices = await ResetCheck.slices(marks, rotationSince, hosted);

    phase = "survivor";
    const survived = `${run}:survivor`;
    const survivor = device("survivor");
    await survivor.open(true);
    await survivor.mutation(seed, { run: survived, n: 0, text: WORD });
    await survivor.idle();
    await hosted.mutation(link, { run: survived });
    const named = await survivor.until<{ _id?: string; v: number }[]>(
      items,
      { run: survived },
      (answer) => answer.length === 2 && answer.every((held) => held._id !== undefined),
    );
    // A device holds only what a held query disclosed, and a field's value only once a read of it
    // loaded it: the watch of whole rows keeps the row its write reads, every field loaded.
    const unhold = survivor.watch(whole, { run: survived }, () => undefined);
    await survivor.until<Kinds[]>(whole, { run: survived }, (answer) => answer.length === 1);
    await survivor.idle();
    await survivor.online(false);
    await survivor.replication((state) => state.status !== "online");
    const item = named[0]?._id ?? "";
    await survivor.mutation(touch, { run: survived, item });
    unhold();
    const replayed = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const beginner = device("beginner");
    await beginner.open(true);
    await replayed;
    await beginner.idle();
    await beginner.destroy();
    const restoredItems = (await hosted.query(items, { run: survived })) as {
      _id: string;
      v: number;
    }[];
    diagnose = () => `: the survivor ${JSON.stringify(survivor.state())}`;
    await survivor.online(true);
    survivor.watch(whole, { run: survived }, () => undefined);
    await survivor.idle();
    const replayedItems = (await hosted.query(items, { run: survived })) as {
      _id: string;
      v: number;
    }[];
    // Whatever the replay's verdict, the device converges on the deployment's list and holds the
    // revisions it kept by then: a wait on the expected verdict alone would never end on another.
    const survivorItems = await survivor.until<{ _id: string; v: number }[]>(
      items,
      { run: survived },
      (answer) => same(answer, replayedItems),
    );
    const survivorRejected = await survivor.until<{ origin: string; code: string | null }[]>(
      rejected,
      { run: survived },
      () => true,
    );
    diagnose = () => "";
    await survivor.destroy();

    phase = "held";
    const held = `${run}:held`;
    // A device of its own: the rotation's and the survivor's resets cleared the reader's admission.
    const holder = device("holder");
    await holder.open(true);
    for (let n = 0; n < ROWS; n += 1) await holder.mutation(seed, { run: held, n, text: `${n}` });
    const heldBefore = await holder.until<Kinds[]>(
      rows,
      { run: held },
      (answer) => answer.length === ROWS,
    );
    await holder.idle();
    diagnose = () => "";
    await holder.destroy();
    const heldSince = await marks.fence(hosted);
    const writeRevived = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: CURRENT_WIRE_CONTRACT_ID, resetting: true });
    const standingHeld = await hosted.query(standing, {});
    const heldRead = await settled(hosted.query(rows, { run: held }));
    const heldWrite = await settled(hosted.mutation(edit, { run: held, suffix: "?" }));
    const standingWritten = await hosted.query(standing, {});
    phase = "held write reset";
    await writeRevived;
    let standingRevived = false;
    const revived = ResetCheck.current(live).then(() => {
      standingRevived = true;
    });
    phase = "held stalled again";
    const revivedSince = await marks.fence(hosted);
    await ResetCheck.stamp({ wire: CURRENT_WIRE_CONTRACT_ID, resetting: true });
    const heldSent = new Sent();
    const reviver = device("reviver", { taps: { sent: heldSent.tap }, late: true });
    await reviver.open(true);
    await reviver.mutation(seed, { run: `${run}:late`, n: 0, text: WORD });
    diagnose = () =>
      `: the stamp ${standingRevived ? "read current again" : "did not read current again"}, the reviver sent ${heldSent.identities} identity reads and ${heldSent.resets} resets, and is ${JSON.stringify(reviver.state())}`;
    phase = "held reset";
    await revived;
    phase = "held answer";
    const heldAfter = await reviver.until<Kinds[]>(
      rows,
      { run: held },
      (answer) => answer.length === ROWS,
    );
    const heldExpected = heldBefore.map((row, at) =>
      at === 0 ? { ...row, text: `${row.text}?` } : row,
    );
    phase = "held push";
    await reviver.idle();
    diagnose = () => "";
    const heldLate = await reviver.tamper(null);
    await reviver.destroy();
    phase = "held slices";
    const heldSlices = await ResetCheck.slices(marks, heldSince, hosted);
    const revivedSlices = await ResetCheck.slices(marks, revivedSince, hosted);

    phase = "stood";
    const standingSent = new Sent();
    const standingDevice = device("standing", { taps: { sent: standingSent.tap } });
    await standingDevice.open(true);
    await standingDevice.idle();
    const restamped = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: CURRENT_WIRE_CONTRACT_ID, resetting: true });
    const standingRun = `${run}:standing`;
    await standingDevice.mutation(seed, { run: standingRun, n: 0, text: WORD });
    diagnose = () =>
      `: the standing device sent ${standingSent.identities} identity reads and ${standingSent.resets} resets, and is ${JSON.stringify(standingDevice.state())}`;
    phase = "standing reset";
    await restamped;
    phase = "standing push";
    await standingDevice.idle();
    diagnose = () => "";
    await standingDevice.destroy();
    const standingRows = (await hosted.query(rows, { run: standingRun })) as Kinds[];

    phase = "deployed";
    const deployedSent = new Sent();
    const deployed = device("deployed", {
      speaks: "deployment",
      taps: { sent: deployedSent.tap },
    });
    await deployed.open(true);
    await deployed.reach((state) => state.protocol === "mismatched");
    await deployed.speaks(null);
    const redeployed = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    diagnose = () =>
      `: the deployed device sent ${deployedSent.identities} identity reads and ${deployedSent.resets} resets, and is ${JSON.stringify(deployed.state())}`;
    phase = "deployed reset";
    await redeployed;
    diagnose = () => "";
    await deployed.destroy();

    phase = "unreached";
    const unreached = `${run}:unreached`;
    const unreachedPage = { run: unreached, paginationOpts: { numItems: ROWS, cursor: null } };
    const seeder = device("seeder");
    await seeder.open(true);
    for (let n = 0; n < ROWS; n += 1)
      await seeder.mutation(seed, { run: unreached, n, text: `${WORD} ${n}` });
    await seeder.until<Kinds[]>(rows, { run: unreached }, (answer) => answer.length === ROWS);
    await seeder.idle();
    await seeder.destroy();
    const unreachedSince = await marks.fence(hosted);
    const unreachedEnded = ResetCheck.current(live);
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const unreachedStale = await hosted.query(standing, {});
    const unreachedRead = await settled(hosted.query(whole, { run: unreached }));
    await hosted.query(plainRows, { run: unreached });
    const unreachedListed = await settled(hosted.query(texts, unreachedPage));
    const unreachedUnbegun = await hosted.query(standing, {});
    const unreachedWrite = await settled(hosted.mutation(edit, { run: unreached, suffix: "!" }));
    const unreachedBegun = await hosted.query(standing, {});
    diagnose = () => ": no device reaches the deployment, whose reset did not end";
    phase = "unreached reset";
    if (unreachedWrite === null) await unreachedEnded;
    diagnose = () => "";
    const unreachedSlices = await ResetCheck.slices(marks, unreachedSince, hosted);
    const unreachedSpent = {
      whole: ResetCheck.spent(marks, unreachedSince, "resets:whole"),
      plain: ResetCheck.spent(marks, unreachedSince, "controls:kinds"),
      edit: ResetCheck.spent(marks, unreachedSince, "resets:edit"),
    };
    const unreachedAfter = (await hosted.query(rows, { run: unreached })) as Kinds[];
    phase = "unreached arrival";
    const comer = device("comer");
    await comer.open(true);
    const comerRead = await comer.until<Kinds[]>(
      rows,
      { run: unreached },
      (answer) => answer.length === ROWS,
    );
    await comer.mutation(edit, { run: unreached, suffix: "+" });
    await comer.idle();
    await comer.destroy();
    const unreachedOn = (await hosted.query(rows, { run: unreached })) as Kinds[];

    await live.close();
    clearTimeout(guard);

    const mixed = seen.filter((answer) => !same(answer, before));
    const check = (ok: boolean, failure: string) => {
      if (!ok) failures.push(failure);
    };
    check(standingBefore === "current", `before the tamper the standing was ${standingBefore}`);
    check(
      before.length === ROWS &&
        before.every((row) => row.text.startsWith(WORD)) &&
        before[0]?.rich.marks.length === 1,
      `the rows read ${JSON.stringify(before)} before the tamper`,
    );
    check(searchedBefore === 1, `the search found ${searchedBefore} titles before the reset`);
    check(standingStale === "stale", `the tampered stamp reads ${standingStale}, not stale`);
    check(
      bareStanding === "unsealed" && bareRows.length === 1 && same(barePage.page, [WORD]),
      `a deployment no mutation stamped read ${bareStanding} and answered ${JSON.stringify(bareRows)} and a page of ${JSON.stringify(barePage)}`,
    );
    check(
      same(staleRead, before) &&
        record(stalePage)?.isDone === false &&
        staleInsert === null &&
        standingRead === "stale",
      `before a reset began a hosted read answered ${JSON.stringify(staleRead)}, a hosted page ${JSON.stringify(stalePage)}, a hosted insert ${JSON.stringify(staleInsert)}, and the standing was ${standingRead}: not the rows, nothing begun`,
    );
    check(
      same(runningWhole, runningPlain),
      `a hosted read during the reset answered ${JSON.stringify(runningWhole)}, a plain one ${JSON.stringify(runningPlain)}`,
    );
    check(
      ResetCheck.even(runningSpent.whole, runningSpent.plain),
      `a hosted read during the reset spent ${JSON.stringify(runningSpent)}, not what a plain read of its rows does`,
    );
    check(
      runningWrote.every((answer, at) =>
        at === 3 ? typeof answer === "string" : answer === null,
      ) &&
        runningMoved === null &&
        runningRemoved === null,
      `hosted writes during the reset answered ${JSON.stringify(runningWrote)} , ${JSON.stringify(runningMoved)} and ${JSON.stringify(runningRemoved)}, not their values`,
    );
    check(
      writtenAfter.length === ROWS - 1 &&
        writtenAfter[0]?.text === `${WORD} 0!` &&
        same(writtenAfter[1]?.set, [7]) &&
        nestedAfter[0]?.text === `${WORD}!` &&
        linkedAfter[0]?.nested.ids?.length === 1,
      `the hosted writes made during the reset left ${JSON.stringify(writtenAfter)}, ${JSON.stringify(nestedAfter)} and ${JSON.stringify(linkedAfter)}`,
    );
    check(
      same(arrivalRead, writtenAfter) && writtenOn[0]?.text === `${WORD} 0!+`,
      `a device after the reset read ${JSON.stringify(arrivalRead)} of the hosted writes and its own write left ${JSON.stringify(writtenOn)}`,
    );
    const failed = (slices: readonly Slice[]) => slices.filter((slice) => slice.failed).length;
    check(
      detectSent.identities === (detectLate > 0 ? 2 : 1) &&
        detectSent.resets === 1 + failed(detected),
      `the device read its identity ${detectSent.identities} times and began ${detectSent.resets} resets after ${detectLate} late refusals and ${failed(detected)} failed slices, not once each, once more for the late ones and a reset for each failed slice`,
    );
    check(detected.length >= 2, `the reset ran in ${detected.length} slices, not several`);
    const overspent = [detected, rotationSlices, heldSlices].flatMap((slices) =>
      ResetCheck.overspent(slices),
    );
    check(
      overspent.length === 0,
      `${overspent.length} reset steps spent past what they were admitted on: ${JSON.stringify(overspent.slice(0, 8))}`,
    );
    const phases = [detected, rotationSlices, heldSlices];
    const reread = phases.flatMap((slices) => ResetCheck.reread(slices));
    check(
      reread.length === 0,
      `${reread.length} delete steps read rows past each one they take, once and once by its delete, and one past them: ${JSON.stringify(reread.slice(0, 4))}`,
    );
    check(
      mixed.length === 0,
      `a hosted watch answered ${mixed.length} mixes of old and reset state, the first ${JSON.stringify(mixed[0])}`,
    );
    check(
      answered.length > 0 && answered.every((answer) => same(answer, before)),
      `the device answered ${JSON.stringify(answered)}: not the values before the reset`,
    );
    check(same(after, before), `after the reset the device read ${JSON.stringify(after)}`);
    check(same(afterHosted, after), "the device and the deployment read the reset rows apart");
    check(searchedAfter === 1, `the search found ${searchedAfter} titles after the reset`);
    check(
      titles.length === 1 && titles[0]?.title === `${WORD} crossing`,
      `the title reads ${JSON.stringify(titles)}`,
    );
    check(
      edited[0]?.text === `${WORD} 0!`,
      `a write after the reset left ${JSON.stringify(edited[0])}`,
    );
    check(same(converged, edited), "a fresh device did not converge on the deployment");
    check(
      same(sizedAfter, sizedBefore) &&
        sizedBefore[0]?.[0]?.list === LONG &&
        sizedBefore[1]?.[0]?.text === CHUNK.length * CHUNKS,
      `the long list and the big text read ${JSON.stringify(sizedAfter.map((at) => at.slice(0, 2)))} after the reset, ${JSON.stringify(sizedBefore.map((at) => at.slice(0, 2)))} before`,
    );
    check(keptAfter.length === 0, `after the reset ${keptAfter.length} values stayed kept`);
    check(
      same(rotationRows, edited) && same(rotationSized, sizedBefore) && rotationKept.length === 0,
      `after a rotation the rows read ${JSON.stringify(rotationRows)} and ${rotationKept.length} values stayed kept`,
    );
    check(
      restoredItems.length === 2 &&
        restoredItems.every((held, at) => held._id !== named[at]?._id && held.v === named[at]?.v),
      `the restored list read ${JSON.stringify(restoredItems)}, before ${JSON.stringify(named)}: not its values under ids minted again`,
    );
    check(
      survivorRejected.length === 1 &&
        survivorRejected[0]?.code === "EMBEDDED_REJECTED" &&
        same(replayedItems, restoredItems) &&
        same(survivorItems, restoredItems),
      `the surviving device's write naming ${item} from before the reset kept ${JSON.stringify(survivorRejected)} and left ${JSON.stringify(replayedItems)} on the deployment and ${JSON.stringify(survivorItems)} on its device, not one rejected revision and the restored list`,
    );
    check(
      standingHeld === "stalled",
      `the held stamp with no slice reads ${standingHeld}, not stalled`,
    );
    check(
      same(heldRead, heldBefore),
      `a hosted query during the reset answered ${JSON.stringify(heldRead)}`,
    );
    check(
      heldWrite === null &&
        standingWritten !== "stalled" &&
        heldSlices.length > revivedSlices.length,
      `a hosted mutation during the stalled reset answered ${JSON.stringify(heldWrite)}, left the standing ${standingWritten} and ran ${heldSlices.length - revivedSlices.length} slices: not its value and the reset revived`,
    );
    check(
      heldSent.identities === (heldLate > 0 ? 2 : 1) &&
        heldSent.resets === 1 + failed(revivedSlices),
      `the reviving device read its identity ${heldSent.identities} times after ${heldLate} late refusals and sent ${heldSent.resets} resets for ${failed(revivedSlices)} failed slices, not one for the stalled answer and one for each failed slice`,
    );
    check(revivedSlices.length >= 1, "no slice ran after the held reset was begun again");
    check(
      same(heldAfter, heldExpected),
      `after the held reset the rows read ${JSON.stringify(heldAfter)}, not ${JSON.stringify(heldExpected)}`,
    );
    check(
      standingSent.identities === 1 || standingSent.identities === 2,
      `the standing device read its identity ${standingSent.identities} times, not once on opening and at most once more, for its write's refusal arriving before its standing read's answer of the reset begun under it`,
    );
    check(
      midwayed.opened &&
        midwayed.identities === 1 &&
        midwayed.asked <= 2 &&
        midwayed.held.length > 0 &&
        midwayed.held.every((pages) => pages === 1),
      `the device opened mid-reset (${midwayed.opened ? "while it ran" : "after it ended"}) answered ${midwayed.ms} ms after the reset ended, having read its identity ${midwayed.identities} times, sent ${midwayed.asked} page reads, ${midwayed.refused} of them refused, and read pages ${JSON.stringify(midwayed.held.slice(0, 8))}: not one identity read, one open, at most one re-run and its one page`,
    );
    check(
      midwayed.errors === 0 && midwayed.tail.errors === 0,
      `the devices opened mid-reset answered ${midwayed.errors} and ${midwayed.tail.errors} errors before they loaded, not none`,
    );
    check(
      deployedSent.identities === 1 && deployedSent.resets === 1,
      `the device mismatched before the deploy read its identity ${deployedSent.identities} times and began ${deployedSent.resets} resets, not once each`,
    );
    check(
      standingRows.length === 1 && standingRows[0]?.text === WORD,
      `the standing device's write made during the reset left ${JSON.stringify(standingRows)}`,
    );
    check(
      unreachedStale === "stale" &&
        unreachedUnbegun === "stale" &&
        Array.isArray(unreachedRead) &&
        unreachedRead.length === ROWS &&
        same(
          record(unreachedListed)?.page,
          [0, 1, 2].map((n) => `${WORD} ${n}`),
        ),
      `on the unreached deployment, ${unreachedStale} then ${unreachedUnbegun}, a hosted read answered ${JSON.stringify(unreachedRead)} and a page ${JSON.stringify(unreachedListed)}`,
    );
    check(
      unreachedSpent.whole.length === 1 &&
        ResetCheck.even(unreachedSpent.whole, unreachedSpent.plain),
      `a hosted read on the unreached deployment spent ${JSON.stringify(unreachedSpent)}, not what a plain read of its rows does`,
    );
    check(
      unreachedWrite === null && unreachedBegun !== "stale" && unreachedSlices.length >= 1,
      `a hosted write on the unreached deployment answered ${JSON.stringify(unreachedWrite)}, left it ${unreachedBegun} and ran ${unreachedSlices.length} slices`,
    );
    check(
      unreachedAfter[0]?.text === `${WORD} 0!` &&
        same(comerRead, unreachedAfter) &&
        unreachedOn[0]?.text === `${WORD} 0!+`,
      `after the reset a hosted write began, the deployment read ${JSON.stringify(unreachedAfter)}, a device ${JSON.stringify(comerRead)}, and its write left ${JSON.stringify(unreachedOn)}`,
    );
    const total = (slices: readonly Slice[]) =>
      slices.reduce(
        (sum, slice) => ({
          documentsRead: sum.documentsRead + slice.documentsRead,
          bytesRead: sum.bytesRead + slice.bytesRead,
          documentsWritten: sum.documentsWritten + slice.documentsWritten,
          bytesWritten: sum.bytesWritten + slice.bytesWritten,
          ms: sum.ms + slice.ms,
          userMs: Math.max(sum.userMs, slice.userMs),
          steps: sum.steps + slice.steps.reduce((ran, step) => ran + step.count, 0),
          failed: sum.failed + (slice.failed ? 1 : 0),
        }),
        {
          documentsRead: 0,
          bytesRead: 0,
          documentsWritten: 0,
          bytesWritten: 0,
          ms: 0,
          userMs: 0,
          steps: 0,
          failed: 0,
        },
      );
    const row: Measured = {
      browser: "node",
      scale,
      workload: "reset",
      ops: detected.length,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      bulk: { rows: scale, chars: size },
      long: { items: LONG, blocks: 2 * BLOCKS },
      big: { chars: CHUNK.length * CHUNKS, bytes: 3 * CHUNK.length * CHUNKS },
      detect: {
        sent: detectSent,
        late: detectLate,
        answersSeen: seen.length,
        slices: detected,
        total: total(detected),
        kinds: ResetCheck.kinds(detected),
        placed: detected.map((slice) => ResetCheck.placed(slice)),
      },
      rotation: {
        slices: rotationSlices,
        total: total(rotationSlices),
        kinds: ResetCheck.kinds(rotationSlices),
        placed: rotationSlices.map((slice) => ResetCheck.placed(slice)),
      },
      survivor: {
        named,
        restored: restoredItems,
        rejected: survivorRejected,
        replayed: replayedItems,
      },
      held: {
        sent: { identities: heldSent.identities, resets: heldSent.resets },
        late: heldLate,
        slices: heldSlices,
        total: total(heldSlices),
        kinds: ResetCheck.kinds(heldSlices),
        placed: heldSlices.map((slice) => ResetCheck.placed(slice)),
      },
      standing: { sent: { identities: standingSent.identities, resets: standingSent.resets } },
      midway: midwayed,
      deployed: { sent: { identities: deployedSent.identities, resets: deployedSent.resets } },
      hosted: {
        running: runningSpent,
        unreached: {
          ...unreachedSpent,
          begun: unreachedBegun,
          slices: unreachedSlices.length,
          total: total(unreachedSlices),
        },
      },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check reset: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check reset: ${failure}`);
    const path = `${out}.backend.${scale}.reset.json`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Replaces the component's stamp, as an operator's `convex import` of its table does. */
  static async stamp(
    this: void,
    { wire, resetting }: { wire: string; resetting: boolean },
  ): Promise<void> {
    const { EMBEDDED_BENCH_PROJECT: project, EMBEDDED_BENCH_CONVEX: convex } = process.env;
    if (project === undefined || convex === undefined)
      throw new Error("the reset check needs EMBEDDED_BENCH_PROJECT and EMBEDDED_BENCH_CONVEX");
    const file = join(project, "contracts.jsonl");
    writeFileSync(
      file,
      `${JSON.stringify({ wire, status: { kind: resetting ? "reset" : "unbegun" } })}\n`,
    );
    const args = ["import", "--component", "embedded", "--table", "contracts", "--replace", "-y"];
    await promisify(execFile)(convex, [...args, file], { cwd: project, env: process.env });
  }

  /** Empties the backend to the state it held before any check ran: its export then. */
  static async fresh(this: void): Promise<void> {
    const {
      EMBEDDED_BENCH_PROJECT: project,
      EMBEDDED_BENCH_CONVEX: convex,
      EMBEDDED_BENCH_EMPTY: empty,
    } = process.env;
    if (project === undefined || convex === undefined || empty === undefined)
      throw new Error(
        "a resetting check needs EMBEDDED_BENCH_PROJECT, EMBEDDED_BENCH_CONVEX and EMBEDDED_BENCH_EMPTY",
      );
    await promisify(execFile)(convex, ["import", empty, "--replace-all", "-y"], {
      cwd: project,
      env: process.env,
    });
  }

  /** The code of a refusal, or what else was thrown. */
  static code(this: void, error: unknown): string {
    if (error instanceof ConvexError) return text(record(error.data)?.code) ?? String(error);
    return String(error);
  }

  /**
   * Answers once the component's standing reads `current`, after it read anything else; `revive`
   * runs each time it reads `stalled`, as a device's identity read answered so would.
   */
  static current(this: void, live: ConvexClient, revive?: () => Promise<unknown>): Promise<void> {
    return new Promise((resolve) => {
      let other = false;
      const stop = live.onUpdate(standing, {}, (answer) => {
        if (answer === "stalled" && revive !== undefined) void revive();
        if (answer !== "current") other = true;
        else if (other) {
          stop();
          resolve();
        }
      });
    });
  }

  /** Answers once the component's standing reads that a reset runs. */
  static resetting(this: void, live: ConvexClient): Promise<void> {
    return new Promise((resolve) => {
      const stop = live.onUpdate(standing, {}, (answer) => {
        if (answer !== "reset" && answer !== "stalled") return;
        stop();
        resolve();
      });
    });
  }

  /** The deployment's rows of `run` once a sequenced edit has landed on the first one's text. */
  static landed(this: void, live: ConvexClient, run: string): Promise<Kinds[]> {
    return new Promise((resolve) => {
      const stop = live.onUpdate(rows, { run }, (answer: Kinds[]) => {
        if (answer[0]?.text.endsWith("!") !== true) return;
        stop();
        resolve(answer);
      });
    });
  }

  /**
   * Every slice of the reset the function log holds from `since`: once a mutation called after
   * the last slice is in it, the log holds each slice before it.
   */
  static async slices(marks: Marks, since: number, hosted: ConvexHttpClient): Promise<Slice[]> {
    await marks.fence(hosted);
    return marks
      .lines(since)
      .filter((event) => event.componentPath === "embedded" && event.identifier === "steps:reset")
      .map((event) => {
        const usage = record(event.usageStats) ?? {};
        return {
          documentsRead: Number(usage.databaseReadDocuments ?? 0),
          bytesRead: Number(usage.databaseReadBytes ?? 0),
          documentsWritten: Number(usage.databaseWriteDocuments ?? 0),
          bytesWritten: Number(usage.databaseWriteBytes ?? 0),
          ms: Math.round(Number(event.executionTime ?? 0) * 1000),
          userMs: Math.round(Number(event.userExecutionTime ?? 0) * 1000),
          failed: event.error !== null && event.error !== undefined,
          steps: ResetCheck.steps(event.logLines),
        };
      });
  }

  static spent(this: void, marks: Marks, since: number, identifier: string): Spent[] {
    return marks
      .lines(since)
      .filter((event) => event.identifier === identifier && event.cachedResult !== true)
      .map((event) => {
        const usage = record(event.usageStats) ?? {};
        return {
          documentsRead: Number(usage.databaseReadDocuments ?? 0),
          bytesRead: Number(usage.databaseReadBytes ?? 0),
          documentsWritten: Number(usage.databaseWriteDocuments ?? 0),
        };
      });
  }

  static even(this: void, runs: readonly Spent[], plain: readonly Spent[]): boolean {
    return (
      runs.length > 0 &&
      runs.length === plain.length &&
      runs.every(
        (run, at) =>
          run.documentsRead === plain[at]?.documentsRead && run.bytesRead === plain[at]?.bytesRead,
      )
    );
  }

  static ran(this: void, marks: Marks, since: number, identifier: string): number {
    return marks
      .lines(since)
      .filter((event) => event.componentPath === "embedded" && event.identifier === identifier)
      .length;
  }

  static steps(this: void, lines: unknown): Step[] {
    const messages = (Array.isArray(lines) ? lines : []).flatMap((line) => {
      const held = record(line)?.messages;
      return Array.isArray(held) ? held.map(String) : [];
    });
    return messages.flatMap((message) => {
      const found = /^'?reset ([\w.]+) (\{.*\})'?$/.exec(message);
      if (found === null) return [];
      const parsed = record(JSON.parse(found[2] ?? "{}")) ?? {};
      const counts = (held: unknown): Counts => {
        const fields = record(held) ?? {};
        return ResetCheck.counts((metric) => Number(fields[metric] ?? 0));
      };
      const least = record(parsed.least) ?? {};
      return [
        {
          step: found[1] ?? "",
          count: Number(parsed.count ?? 0),
          admitted: counts(parsed.admitted),
          spent: counts(parsed.spent),
          largest: counts(parsed.largest),
          most: counts(parsed.most),
          least: Object.fromEntries(
            COUNTED.filter((metric) => metric in least).map((metric) => [
              metric,
              Number(least[metric]),
            ]),
          ),
          over: Number(parsed.over ?? 0),
          first: parsed.first,
          changes: Number(parsed.changes ?? 0),
          runs: Number(parsed.runs ?? 0),
          work: Number(parsed.work ?? 0),
          heaviest: Number(parsed.heaviest ?? 0),
        },
      ];
    });
  }

  static counts(this: void, of: (metric: (typeof COUNTED)[number]) => number): Counts {
    return {
      databaseQueries: of("databaseQueries"),
      documentsRead: of("documentsRead"),
      bytesRead: of("bytesRead"),
      documentsWritten: of("documentsWritten"),
      bytesWritten: of("bytesWritten"),
    };
  }

  static overspent(this: void, slices: readonly Slice[]): { slice: number; step: Step }[] {
    return slices.flatMap((slice, at) =>
      slice.steps.filter((step) => step.over > 0).map((step) => ({ slice: at, step })),
    );
  }

  /** {@link Cost}: the delete steps of a slice reading a row they did not take, or one twice. */
  static reread(
    this: void,
    slices: readonly Slice[],
  ): { slice: number; step: string; read: number; deleted: number; count: number }[] {
    return slices.flatMap((slice, at) =>
      slice.steps
        .filter(
          (step) =>
            step.step.startsWith("delete.") &&
            step.spent.documentsRead > 2 * step.spent.documentsWritten + step.count,
        )
        .map((step) => ({
          slice: at,
          step: step.step,
          read: step.spent.documentsRead,
          deleted: step.spent.documentsWritten,
          count: step.count,
        })),
    );
  }

  static placed(
    this: void,
    slice: Slice,
  ): { changes: number; runs: number; writes: number; work: number } {
    return slice.steps.reduce(
      (sum, step) => ({
        changes: sum.changes + step.changes,
        runs: sum.runs + step.runs,
        writes: sum.writes + (step.step === "place" || step.step === "create" ? step.count : 0),
        work: sum.work + step.work,
      }),
      { changes: 0, runs: 0, writes: 0, work: 0 },
    );
  }

  static kinds(this: void, slices: readonly Slice[]): Record<string, unknown> {
    const kinds = new Map<
      string,
      {
        count: number;
        over: number;
        admitted: Counts;
        spent: Counts;
        largest: Counts;
        most: Counts;
        least: Partial<Counts>;
        first: unknown;
      }
    >();
    for (const step of slices.flatMap((slice) => slice.steps)) {
      const held = kinds.get(step.step) ?? {
        count: 0,
        over: 0,
        admitted: ResetCheck.counts(() => 0),
        spent: ResetCheck.counts(() => 0),
        largest: ResetCheck.counts(() => 0),
        most: ResetCheck.counts(() => 0),
        least: {},
        first: undefined,
      };
      held.count += step.count;
      held.over += step.over;
      held.first ??= step.first;
      for (const metric of COUNTED) {
        held.admitted[metric] += step.admitted[metric];
        held.spent[metric] += step.spent[metric];
        held.largest[metric] = Math.max(held.largest[metric], step.largest[metric]);
        held.most[metric] = Math.max(held.most[metric], step.most[metric]);
        const least = step.least[metric];
        if (least !== undefined) held.least[metric] = Math.min(held.least[metric] ?? least, least);
      }
      kinds.set(step.step, held);
    }
    return Object.fromEntries(kinds);
  }
}

/**
 * `oracle [count] [from]`, `oracle seed <n>`: generated histories against the deployment's real
 * chunked field ({@link System}), each held to the plain-Convex {@link Model}. A run draws seeds
 * `from`..`from + count - 1`, stops at the first failure, shrinks it (devices, the seed's size,
 * each handler's correction, then steps, deleting while the same check fails with the same message
 * shape) and prints the
 * shortest failing history with its step log; `seed <n>` replays one seed and shrinks it. Every
 * line states the wall and CPU time it took, and the last the histories a second. Each seed also
 * draws a history of application calls through the whole push path ({@link Replay}); `calls <n>`
 * runs one with its log; `behind` the behind check's push, every run ending after its record
 * ({@link Behind}); `large [texts...]` the live `nested` check's large stage, counted; `child` the
 * live `settled` check's `child minted` stage ({@link Replay.child}); `torn [seed]` one seed's
 * `torn` shape with its log ({@link Replay.torn}), which every run of seeds also draws for each
 * seed, its torn reads counted by class (docs/spec/fields/merge.yaml, Cut); `cut [seed]` one
 * seed's `cut` shape ({@link Replay.cut}), two field-log fields of one row read after each job,
 * drawn for each seed too (docs/spec/fields/log.yaml, Control); `pair [seed]` the `pair` shape
 * ({@link Replay.pair}), a held text and a held map of one row read after each job while a record
 * flips in one of them, drawn once a run (docs/spec/fields/log.yaml, Settled); `beyond [seed]` the
 * `beyond` shape ({@link Replay.beyond}), a record inserting a row and writing two rows, one past a
 * document's bytes, read after its push and each job, drawn once a run (docs/spec/fields/log.yaml,
 * Deferred); `pins [seed]` the `pins` shape ({@link Replay.pins}), a replayed record storing the
 * ids of a list's and a tree's items its argument names in another table, held to plain Convex's
 * (docs/spec/fields/lineage.yaml, Row); `reads [seed]` the `reads` shape ({@link Replay.reads}), a replayed record reading two
 * rich texts of one row that another device's settled record moved, drawn once a run
 * (docs/spec/fields/log.yaml, Reads); `away [seed]` the `away` shape ({@link Replay.away}), a
 * device's records typed offline over another device's and a hosted client's settled writes,
 * pushed together and held to plain Convex's characters, drawn once a run; `trailed [seed]` the
 * `trailed` shape ({@link Replay.trailed}), a device's call of a list insert that defers and a
 * range taken out behind the list's seed, held to plain Convex's items, drawn once a run;
 * `beside [seed]` the `beside` shape ({@link Replay.beside}), a record naming a row's rich text
 * whose run writes back the `gloss` it read beside it, held to plain Convex's texts, drawn once a run;
 * `restore [seed]` the `restore` shape ({@link Replay.restore}), a restore of a savepoint over a
 * rich text and a list beside another device's concurrent writes to both, held to its device's
 * edit applied at head, drawn once a run; `forged [seed]` the same restore with its device's rich
 * text row carrying ops its run never wrote, held to the run's write at head, drawn once a run;
 * `rewrite [seed]` the `rewrite` shape
 * ({@link Replay.rewrite}), a record whose run reads a rich text and a list at head and cuts them,
 * deleting another device's concurrent writes, held to plain Convex's values, drawn once a run;
 * `rivals [seed]` the `rivals` shape ({@link Replay.rivals}), the entered view of a field beside
 * the one a record names, on one snapshot with another device's push and with a fold of the row's
 * other field, its reads the other's writes land in counted, drawn once a run; `stored [seed]` the
 * `stored` shape ({@link Replay.stored}), a walk reaching a plainly written field beside before it
 * names it, held to the same records each pushed alone, drawn once a run;
 * `whole [seed]` the `whole` shape ({@link Replay.whole}), a
 * record inserting a row and writing a held text whose hold the other device's unfolded rows push
 * past a document's bytes, drawn once a run (docs/spec/fields/log.yaml, Hold); `wait` the
 * `wait` shape ({@link Replay.wait}), a record held on its row's backlog and sent again, run once a
 * run; `raw` the `raw` shape ({@link Replay.raw}), an operator's plain write of a held list past
 * half a document, then a device's append, each settled, the device's settle carrying the list
 * into the row's fold and out of it once, drawn once a run (docs/spec/fields/log.yaml, Unmoved);
 * `seeks` what a
 * row's settle spends at 1, 4 and 8 rich texts and at 1, 4 and 8 held texts ({@link Replay.seeks});
 * `heads` what a push of a record naming a row's rich text spends, alone and in a walked run, at 1,
 * 4 and 16 rich texts of the row started ({@link Replay.heads}); `apart` three devices' pushes of a
 * held field each of one row, the reads of each that another push or the row's settle lands in
 * beyond the row, at 1 and 10 rounds ({@link Replay.apart}), run once a run; `rooms <path>` the room order's
 * TypeScript port against the lines the Rust port wrote ({@link Rooms}); `admitted` a device's
 * directory row through its account's `Remove`, `Add` and `Reset` ({@link Admission}); `roomed` the
 * deployment's half of a room ({@link Roomed}); `succeeded` the deployment's admission of a
 * successor root ({@link Successors}), `reskip` among it. Every history's cost is judged as its
 * values are (`costs.ts`): its conflicts, crossings and touched documents are classes too, a
 * listed one (`reds.json`, side `deployment`) reported and not failed.
 */
import { performance } from "node:perf_hooks";

import { type Carried, Carry, type Count, type Shape } from "./carry";
import { type History, Histories, SIZES, type Step } from "./history";
import { AXES, Growth, KINDS } from "./growth";
import { Behind } from "./behind";
import { Admission } from "./admitted";
import { Roomed } from "./roomed";
import { Successors } from "./succeeded";
import { FIELDED } from "./fielded";
import { Hashed } from "./hashed";
import { App } from "./app";
import { Replay, type Settled, type Torn } from "./replay";
import { Rooms } from "./rooms";
import reds from "./reds.json";
import { type Failure, type Ran, System } from "./system";
import { errorMessage } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { LIMITS } from "../../src/lib/limits";
import type { Kind } from "../../src/sequence/schema";

/** A failure's class: its check, where it was read, and what differed, without the tokens. */
const shape = (failure: Failure): string => {
  const [where, ...rest] = failure.message.split(": ");
  const what = rest
    .join(": ")
    .replace(/"[^"]*"/g, "_")
    .replace(/[0-9]+/g, "#")
    .replace(/(_, )+_/g, "_")
    .replace(/, \.\.\./g, "")
    .replace(/[a-z]?# token\(s\)/g, "tokens")
    .slice(0, 60);
  return `${failure.check} | ${where} | ${what}`;
};
const classed = (history: History, failure: Failure): string =>
  `${history.unstarted ? "unstarted " : ""}${history.named === true ? "named " : ""}${shape(failure)}`;
/** A cost failure's class (`costs.ts`): its check and what it names, the counts aside. */
const costed = (failure: Failure): string =>
  `cost ${failure.check} | ${failure.message.split(": ")[0] ?? ""}`;
/** The deployment's failure classes `reds.json` lists (a row of side `deployment` naming a
 * `class`), each with its owner: a listed class is reported, not failed; an unlisted one fails, and
 * so does a listed one whose seed ran without it. Only the integrator adds a row; a fix deletes it. */
const LISTED: ReadonlyMap<string, { readonly owner: string; readonly seed: number }> = new Map(
  reds.flatMap((row): [string, { owner: string; seed: number }][] =>
    row.side === "deployment" &&
    "class" in row &&
    typeof row.class === "string" &&
    "seed" in row &&
    typeof row.seed === "number"
      ? [[row.class, { owner: row.owner, seed: row.seed }]]
      : [],
  ),
);

/** Every class a run of `history` failed: its values' and each of its costs'. */
const classes = (history: History, ran: Ran): Set<string> =>
  new Set([
    ...(ran.failure === undefined ? [] : [classed(history, ran.failure)]),
    ...ran.costs.map(costed),
  ]);

class Shrink {
  runs = 0;

  constructor(private readonly target: string) {}

  async #fails(history: History): Promise<boolean> {
    this.runs += 1;
    return classes(history, await new System(history).run()).has(this.target);
  }

  async run(start: History): Promise<History> {
    let held = start;
    for (let moved = true; moved;) {
      moved = false;
      for (let gone = held.devices - 1; gone >= 0 && held.devices > 1; gone -= 1) {
        const fewer = Histories.without(held, gone);
        if (await this.#fails(fewer)) {
          held = fewer;
          moved = true;
        }
      }
      for (const size of SIZES) {
        if (size >= held.size) break;
        const smaller = { ...held, size };
        if (await this.#fails(smaller)) {
          held = smaller;
          moved = true;
          break;
        }
      }
      for (const [at, step] of held.steps.entries()) {
        if (step.t !== "write" || (step.run ?? 0) < 0.7) continue;
        const steps = held.steps.map((each, i) => (i === at ? { ...step, run: 0 } : each));
        const plainer = { ...held, steps };
        if (await this.#fails(plainer)) {
          held = plainer;
          moved = true;
        }
      }
      for (let chunk = Math.max(1, held.steps.length >> 1); chunk >= 1; chunk >>= 1)
        for (let at = held.steps.length - chunk; at >= 0; at -= chunk) {
          const steps = [...held.steps.slice(0, at), ...held.steps.slice(at + chunk)];
          const shorter = { ...held, steps };
          if (await this.#fails(shorter)) {
            held = shorter;
            moved = true;
          }
        }
    }
    return held;
  }
}

const seconds = (ms: number): string => `${(ms / 1000).toFixed(2)} s`;

/** A cost class of a seed's application calls, shrunk to the fewest calls that still meet it,
 * printed with that run's log. */
const replayed = async (seed: number, target: string): Promise<void> => {
  for (let most = 1; ; most += 1) {
    const replay = new Replay(seed, most);
    const ran = await replay.run();
    const found = ran.costs.find((cost) => `calls ${costed(cost)}` === target);
    if (found === undefined && most < ran.calls) continue;
    process.stdout.write(
      [
        `shrunk calls seed ${seed} to ${most} call(s): ${target}`,
        ...(found === undefined ? [] : [`  at call ${found.step}: ${found.message}`]),
        ...replay.lines,
        "",
      ].join("\n"),
    );
    return;
  }
};

const report = async (history: History, began: number, target?: string): Promise<void> => {
  const first = await new System(history).run();
  if (first.failure === undefined && target === undefined) return;
  const shrinking = performance.now();
  const shrink = new Shrink(
    target ?? (first.failure === undefined ? "" : classed(history, first.failure)),
  );
  const shrunk = await shrink.run(history);
  const logged = new System(shrunk, true);
  const ran = await logged.run();
  const now = performance.now();
  process.stdout.write(
    [
      `shrunk seed ${history.seed}: ${history.steps.length} steps, ${history.devices} devices, size ${history.size} -> ${shrunk.steps.length} steps, ${shrunk.devices} devices, size ${shrunk.size} (${shrink.runs} runs, ${seconds(now - shrinking)}; command to counterexample ${seconds(now - began)})`,
      `  replay: ${JSON.stringify(shrunk)}`,
      `  kind ${shrunk.kind}; fails ${ran.failure?.check ?? "none"} at step ${ran.failure?.step ?? "-"}: ${ran.failure?.message ?? "passed when replayed"}`,
      ...(target === undefined
        ? []
        : ran.costs
            .filter((cost) => costed(cost) === target)
            .map((cost) => `  ${target} at step ${cost.step}: ${cost.message}`)),
      ...logged.lines,
      "",
    ].join("\n"),
  );
};

/** `ORACLE_SKIP=hosted,plain`: the drawn histories without those steps, to tell which step a
 * class of failure needs. */
const listed = (name: string): Set<string> =>
  new Set((process.env[name] ?? "").split(",").filter((t) => t !== ""));
const skipped = listed("ORACLE_SKIP");
/** `ORACLE_SETTLE_AFTER=hosted`: each such step followed by a settle, its window closed. */
const settled = listed("ORACLE_SETTLE_AFTER");
/** `ORACLE_RUN=0`: every write's replayed handler drawn at that fraction (0 writes what its ops
 * render, so no correction), to tell whether a class needs a correction. */
const pinned = process.env.ORACLE_RUN === undefined ? undefined : Number(process.env.ORACLE_RUN);
const drawn = (seed: number): History => {
  const history = Histories.draw(seed);
  return {
    ...history,
    steps: history.steps.flatMap((step): Step[] => {
      if (skipped.has(step.t)) return [];
      const run = step.t === "write" && pinned !== undefined ? { ...step, run: pinned } : step;
      return settled.has(step.t) ? [run, { t: "settle" }] : [run];
    }),
  };
};

/** {@link Carry} at 1 and 10 records and fields of one row, and 10 records on 10 rows: a run hands
 * each field of the rows its records write once and each record the fields it moved, at most
 * `fields x rows + records` entries; a record replayed alone at most the fields of its own row and
 * one a field the call's records before it named, 63 at most under the 64-context push bound; the
 * call reads every field of a row it writes; and a record reads a field an earlier record named on
 * another row as `S`. One record naming 1 to 1,000 fields of one row, unstarted and started, prints
 * what its check, view, admit, log and hold read, and whether the ranges the meters reserve fit
 * Convex's, reported, not gated, as are the hand-offs {@link Carry.directions} weighs. One record
 * naming one held field of each of 1 to 15,000 rows writes no chunk document twice, and no more
 * documents than the meters predict; one naming a held field of each of {@link SHAPES} and
 * {@link CHUNKED} writes no fewer than 1/1.6 of them; and one whose prediction crosses Convex's
 * 16,000 documents written is refused typed before it runs, committing nothing. */
const LIST: Kind = { kind: "list", item: { kind: "map", fields: [] } };
const TREE: Kind = { kind: "tree", item: { kind: "map", fields: [] } };
const TEXT: Kind = { kind: "text" };

/** Held kinds declaring one to six containers, each with a value of items without ids. */
const SHAPES: readonly (readonly [string, Shape])[] = [
  ["a list", { kind: LIST, items: [{ k: "t1" }, { k: "t2" }] }],
  [
    "a map of two lists",
    {
      kind: {
        kind: "map",
        fields: [
          ["a", LIST],
          ["b", LIST],
        ],
      },
      items: { a: [{ k: "x" }], b: [{ k: "y" }] },
    },
  ],
  [
    "a map of four lists and two trees",
    {
      kind: {
        kind: "map",
        fields: [
          ["a", LIST],
          ["b", TREE],
          ["c", LIST],
          ["d", LIST],
          ["e", TREE],
          ["f", LIST],
        ],
      },
      items: { a: [{ k: "a" }], b: [{ k: "b" }], c: [{ k: "c" }], d: [{ k: "d" }], e: [], f: [] },
    },
  ],
  [
    "a map of three texts",
    {
      kind: {
        kind: "map",
        fields: [
          ["t", TEXT],
          ["u", TEXT],
          ["w", TEXT],
        ],
      },
      items: { t: "hello", u: "a", w: "" },
    },
  ],
];

/** 300 items of 22 to 38 bytes each, past one chunk's bound. */
const ITEMS = Array.from({ length: 300 }, (_, at) => ({ k: `t${at}`.repeat(8) }));

/** A 12 KB text, three chunks' bounds. */
const TWELVE = "abcdefgh".repeat(1537);

/** Held values past one chunk's bound, whose holds write a body and a map a chunk a re-key cuts,
 * which the hold measures as it writes them (docs/spec/fields/log.yaml, Hold), and the rows
 * each is counted at. */
const CHUNKED: readonly (readonly [string, Shape, readonly number[], number?])[] = [
  ["a text of three chunks' bounds", { kind: TEXT, items: TWELVE }, [1, 1000]],
  ["a list of 300 items", { kind: LIST, items: ITEMS }, [1, 1000]],
  ["a 1 MB text", { kind: TEXT, items: "abcdefgh".repeat(125_000) }, [1]],
  [
    "a text of 8,000 one-byte chars then 1,400 three-byte ones",
    { kind: TEXT, items: `${"a".repeat(8000)}${"\u8a9e".repeat(1400)}` },
    [1],
  ],
  [
    "a map of a list of 300 items, a tree of 300 nodes and a 12 KB text",
    {
      kind: {
        kind: "map",
        fields: [
          ["a", LIST],
          ["b", TREE],
          ["t", TEXT],
        ],
      },
      items: { a: ITEMS, b: ITEMS, t: TWELVE },
    },
    [1, 100],
  ],
];

/** Rows of a 12 KB text, whose holds write 8 documents each (16,800 in all), past Convex's
 * 16,000: the hold rolls back and logs every field for the settle (docs/spec/fields/log.yaml,
 * Hold). */
const CROSSING = 2100;

/** Rows of a 36 KB text one record rewrites within Convex's 16 MiB and 4,096 index ranges and the
 * 256 commands a record names, whose hold's chunks and patches would write twice as much again: the
 * hold rolls back and the settle folds every field. 1,000 rows of 12 KB are refused typed on the
 * push's index ranges, 300 on its commands, before the record runs. */
const SPREAD = 200;

const born = (stand: string): boolean =>
  stand === "born" || stand === "gone" || stand === "replaced";

const carry = async (): Promise<boolean> => {
  const sizes = [1, 10];
  const counted: Carried[] = [];
  for (const records of sizes)
    for (const fields of sizes) counted.push(await new Carry(records, fields).run());
  counted.push(await new Carry(10, 1, 10).run());
  counted.push(await new Carry(64, 1, 64).run());
  let held = true;
  const cross = await new Carry(2, 1, 2).cross();
  process.stdout.write(
    `carry: cross-row, a record reading a field the call's record before it named on another row reads it as S: run ${cross.run}, alone ${cross.alone}\n`,
  );
  for (const rows of [LIMITS.arrayItems + 1, LIMITS.documentsWritten]) {
    const { record, answer, replay, replayed, bytes, push, entry } = new Carry(1, 1, rows).lists();
    held &&=
      record.decoded &&
      replay.decoded &&
      replayed.decoded &&
      entry.decoded &&
      Math.max(record.sent, answer.sent, replay.sent, replayed.sent, push.sent, entry.sent) <=
        LIMITS.arrayItems;
    process.stdout.write(
      `carry: lists, 1 record inserting ${rows} row(s) each holding a held field, the most items an array holds, as the call spelled it before -> as it goes (at most Convex's ${LIMITS.arrayItems}): record ${record.flat} -> ${record.sent} (decoded ${record.decoded}); answer ${answer.flat} -> ${answer.sent}; replay transport ${replay.flat} -> ${replay.sent} (decoded ${replay.decoded}); its answer ${replayed.flat} -> ${replayed.sent} (decoded ${replayed.decoded}); fields/push, fields/refuse and fields/collect ${push.flat} -> ${push.sent}; a held field of ${rows} containers ${entry.flat} -> ${entry.sent} (decoded ${entry.decoded}); ${bytes} B (${(bytes / rows).toFixed(1)} a row)\n`,
    );
  }
  const split = await new Carry(3, 1, 3).split();
  process.stdout.write(
    `carry: split, a run's first record run again after its run ended is handed no field only a later record named: ${split}\n`,
  );
  held &&= cross.run && cross.alone && split;
  for (const { records, fields, rows, run, alone, unnamed } of counted) {
    const bound = fields * rows + records;
    held &&= run.entries <= bound && alone.most <= fields + records - 1 && unnamed.fields === 0;
    process.stdout.write(
      `carry: ${records} record(s), ${fields} field(s) on ${rows} row(s): run ${run.entries} entries ${run.bytes} B (bound ${bound}), ${run.calls} call(s); each record alone ${alone.entries} entries ${alone.bytes} B, at most ${alone.most} a record (bound ${fields + records - 1}), ${alone.calls} call(s); unread ${unnamed.fields} field(s) of a written row (${unnamed.bytes} B of head)\n`,
    );
  }
  for (const [records, fields, rows] of [
    [10, 1, 10],
    [64, 1, 64],
    [10, 10, 1],
    [64, 1, 8],
  ] as const) {
    const { run, whole, alone, every, missed, restarts } = await new Carry(
      records,
      fields,
      rows,
    ).directions();
    const against = (count: Count): string =>
      `${count.entries} entries ${count.bytes} B (${run.entries === 0 ? "-" : (count.entries / run.entries).toFixed(2)}x)`;
    process.stdout.write(
      `carry: directions, ${records} record(s), ${fields} field(s) on ${rows} row(s), against one run's ${run.entries} entries ${run.bytes} B: alone handed every field named before it ${against(whole)}; alone by need reading its own row ${against(alone)}; by need reading every row before it ${against(every)}; missing every row before it ${against(missed)} in ${missed.again} replay(s) again; runs beginning every second record ${against(restarts)} (reported, not gated)\n`,
    );
  }
  const each = (spent: { ranges: number; gets: number }, by: number): string =>
    `${spent.ranges} ranges ${spent.gets} gets (${(spent.ranges / by).toFixed(2)} / ${(spent.gets / by).toFixed(2)} each)`;
  /** The ranges the meter held back against those the call's transaction spent, a point read
   * counted as Convex counts it, a range, and the check's reads on its stale snapshot none: never
   * fewer, and, where the hold runs, within 1.6x past 1,000 fields or rows, where the once term,
   * which holds the cloud's module loads and admit this store does not count, is spread. */
  const reserve = (spent: number, reserved: number, by: number, holds = true) => ({
    held: spent <= reserved && (by < 1000 || !holds || reserved <= 1.6 * spent),
    text: `the transaction spent ${spent} ranges and gets, reserved ${(reserved / spent).toFixed(2)}x${by < 1000 || !holds ? "" : " (at most 1.60x)"}`,
  });
  for (const stand of ["unstarted", "started"] as const)
    for (const fields of [1, 4, 8, 10, 100, 1000]) {
      const { check, view, admit, log, hold, reserved, unfolded, past, charged } = await new Carry(
        1,
        fields,
      ).wide(stand);
      const ranges = check.ranges + admit.ranges + log.ranges + hold.ranges;
      const reserving = reserve(charged, reserved, fields);
      held &&= unfolded === 0 && past.size === 0 && reserving.held;
      process.stdout.write(
        `carry: wide, 1 record naming ${fields} ${stand} held field(s) of one row: check ${each(check, fields)}, of it view ${each(view, fields)}; admit ${each(admit, fields)}; log ${each(log, fields)}; hold ${each(hold, fields)}; ${ranges} ranges (${(ranges / fields).toFixed(2)} a field), ${unfolded} field(s) left unfolded; reserved ${reserved} ranges, ${reserved > LIMITS.indexRanges ? "past" : "within"} Convex's ${LIMITS.indexRanges} (reported, not gated); ${reserving.text}\n`,
      );
    }
  const documents = (written: Readonly<Record<string, number>>, rows: number): string => {
    const all = Object.values(written).reduce((sum, n) => sum + n, 0);
    const tables = Object.entries(written)
      .map(([table, n]) => `${table} ${n}`)
      .join(", ");
    return `${all} documents (${(all / rows).toFixed(2)} a row: ${tables})`;
  };
  for (const stand of [
    "born",
    "gone",
    "deferred",
    "unstarted",
    "started",
    "reborn",
    "kept",
    "member",
    "replaced",
  ] as const)
    for (const rows of stand === "gone" || stand === "kept" || stand === "member"
      ? [1, 100]
      : stand === "born" || stand === "replaced"
        ? [1, 10, 100, 1000, LIMITS.arrayItems + 1, 10_000, 15_000]
        : [1, 10, 100, 1000, 10_000]) {
      const crossed = await new Carry(1, 1, rows).wide(stand).catch((error: unknown) => {
        const text = errorMessage(error);
        if (text !== Limit.text("databaseQueries")) throw error;
        return text;
      });
      if (typeof crossed === "string") {
        held = false;
        process.stdout.write(
          `carry: rows, 1 record naming 1 held field of each of ${rows} ${stand} row(s): CROSSED in its call: ${crossed}\n`,
        );
        continue;
      }
      if (crossed.refused !== undefined) {
        held &&= crossed.reserved > LIMITS.indexRanges;
        process.stdout.write(
          `carry: rows, 1 record naming 1 held field of each of ${rows} ${stand} row(s): refused limitExceeded before it ran, reserved ${crossed.reserved} ranges past Convex's ${LIMITS.indexRanges} (${(crossed.reserved / rows).toFixed(2)} a row): ${crossed.refused}; plain Convex's run of it reads ${rows} row(s), ${rows < LIMITS.indexRanges ? "within its limit (reported, not gated)" : "past its limit"}\n`,
        );
        continue;
      }
      const {
        check,
        view,
        admit,
        log,
        hold,
        reserved,
        unfolded,
        written,
        rewritten,
        predicted,
        scheduled,
        moved,
        past,
        receipt,
        charged,
      } = crossed;
      const all = Object.values(written).reduce((sum, n) => sum + n, 0);
      held &&=
        past.size === 0 &&
        (unfolded === 0 || stand === "member") &&
        moved === 0 &&
        rewritten === 0 &&
        all <= LIMITS.documentsWritten &&
        (receipt === undefined || receipt.repeated);
      const ranges = check.ranges + admit.ranges + log.ranges + hold.ranges;
      const gets = check.gets + admit.gets + log.gets + hold.gets;
      const reserving = reserve(charged, reserved, rows, stand !== "deferred");
      if (
        stand === "deferred" ||
        stand === "unstarted" ||
        stand === "started" ||
        stand === "reborn"
      )
        held &&= reserving.held;
      process.stdout.write(
        `carry: rows, 1 record naming 1 held field of each of ${rows} ${stand} row(s): check ${each(check, rows)}, of it view ${each(view, rows)}; admit ${each(admit, rows)}; log ${each(log, rows)}; hold ${each(hold, rows)}; ${ranges} ranges ${gets} gets (${(ranges / rows).toFixed(2)} / ${(gets / rows).toFixed(2)} a row), ${unfolded} field(s) left unfolded; reserved ${reserved} ranges, ${reserved > LIMITS.indexRanges ? "past" : "within"} Convex's ${LIMITS.indexRanges} (reported, not gated)${born(stand) ? "" : `, ${reserving.text}`}; wrote ${documents(written, rows)}, ${rewritten} chunk document(s) written again${born(stand) ? "" : `, predicted ${predicted} (${all === 0 ? "-" : (predicted / all).toFixed(2)}x)`}, ${scheduled} job(s) scheduled${stand === "kept" ? `, ${moved} field(s) started re-minting an _id` : stand === "replaced" ? `, ${moved} field(s) answered otherwise than the row's digest` : stand === "member" ? `, ${moved} field(s) started not Raw, ${admit.ranges + log.ranges + hold.ranges === 0 ? "its record refused" : "its record admitted"}` : ""}${receipt === undefined ? "" : `; receipt ${receipt.documents} document(s), ${receipt.bytes} B (${(receipt.bytes / rows).toFixed(1)} a row; ${receipt.before} B spelled as before), most ${receipt.most} items an array, ${receipt.verdicts} verdict(s) kept, ${receipt.bare} bare field(s) kept ${receipt.repeated ? "as the push answered them" : "NOT as the push answered them"}`}; ${past.size === 0 ? `every array within Convex's ${LIMITS.arrayItems} items and document within its ${LIMITS.documentBytes} B` : `PAST Convex's ${LIMITS.arrayItems} items an array or ${LIMITS.documentBytes} B a document (fails untyped): ${[...past].map(([what, most]) => `${what} ${most}`).join(", ")}`}\n`,
      );
    }
  for (const [name, shape] of [SHAPES[0], SHAPES[1]] as const)
    for (const stand of ["unstarted", "started"] as const) {
      const rows = 1000;
      const { reserved, refused, charged, unfolded, past } = await new Carry(
        1,
        1,
        rows,
        shape,
      ).wide(stand, true);
      held &&=
        refused === undefined
          ? charged <= LIMITS.indexRanges && unfolded === 0 && past.size === 0
          : refused === Limit.text("databaseQueries") && reserved + rows > LIMITS.indexRanges;
      process.stdout.write(
        `carry: handler, 1 record whose handler patches each of ${rows} ${stand} row(s) of ${name} and names its held field: ${refused === undefined ? `the transaction spent ${charged} ranges and gets with the handler's, ${charged <= LIMITS.indexRanges ? "within" : "PAST"} Convex's ${LIMITS.indexRanges}, ${unfolded} field(s) left unfolded` : `refused limitExceeded, the hold's reserve and the handler's ${rows} reads ${reserved + rows} past Convex's ${LIMITS.indexRanges}: ${refused}`}; reserved ${reserved} for the hold, its read of each row the handler's patch (plain Convex's run reads ${rows})\n`,
      );
    }
  for (const rows of [100, 1000, 10_000]) {
    const viewed = await new Carry(1, 1, rows + 1).viewed().catch((error: unknown) => {
      const text = errorMessage(error);
      if (text !== Limit.text("databaseQueries")) throw error;
      return text;
    });
    if (typeof viewed === "string") {
      held = false;
      process.stdout.write(
        `carry: viewed, 1 record naming 1 held field of 1 row before 1 naming 1 of each of ${rows} unstarted row(s): CROSSED in its call: ${viewed}\n`,
      );
      continue;
    }
    held &&= viewed.spent <= LIMITS.indexRanges && viewed.cut === viewed.viewed < viewed.rows;
    process.stdout.write(
      `carry: viewed, 1 record naming 1 held field of 1 row before 1 naming 1 of each of ${rows} unstarted row(s): the check viewed ${viewed.viewed} of the second's ${viewed.rows} field(s) in its transaction, ${viewed.checked} ranges through the check (${(viewed.checked / (viewed.viewed + 1)).toFixed(2)} a field viewed), ${viewed.spent} through the first record's log and hold, ${viewed.spent <= LIMITS.indexRanges ? "within" : "PAST"} Convex's ${LIMITS.indexRanges}, ${viewed.reserved} held back for the first record and the line; ${viewed.cut ? "the second record ends the call at its boundary" : "the second record runs in the call"}${viewed.cut === viewed.viewed < viewed.rows ? "" : " (NOT as the check viewed it)"}\n`,
    );
  }
  for (const [name, shape, counts, most = 1.6] of [
    ...SHAPES.map(([name, shape]) => [name, shape, [1, 1000]] as const),
    ...CHUNKED,
    ["a 12 KB text", { kind: TEXT, items: TWELVE }, [CROSSING], 1.6] as const,
  ])
    for (const stand of ["unstarted", "started"] as const)
      for (const rows of counts) {
        if (rows === CROSSING && stand === "started") continue;
        const {
          reserved,
          written,
          rewritten,
          predicted,
          past,
          refused,
          bytes,
          charged,
          unfolded,
          logged,
        } = await new Carry(1, 1, rows, shape).wide(stand);
        if (refused !== undefined) {
          held &&= refused === Limit.text("databaseQueries") && reserved > LIMITS.indexRanges;
          process.stdout.write(
            `carry: shapes, 1 record naming 1 ${stand} held field, ${name}, of each of ${rows} row(s): refused limitExceeded before it ran, reserved ${reserved} ranges past Convex's ${LIMITS.indexRanges} (${(reserved / rows).toFixed(2)} a row): ${refused}; plain Convex's run of it reads ${rows} row(s), ${rows < LIMITS.indexRanges ? "within its limit (reported, not gated)" : "past its limit"}\n`,
          );
          continue;
        }
        const all = Object.values(written).reduce((sum, n) => sum + n, 0);
        const reserving = reserve(charged, reserved, rows);
        const rolled = logged === rows;
        held &&=
          rewritten === 0 &&
          past.size === 0 &&
          bytes <= LIMITS.bytesWritten &&
          all <= LIMITS.documentsWritten &&
          reserving.held &&
          (unfolded === 0 || rolled) &&
          (rows !== CROSSING || rolled) &&
          (stand === "started" || rolled || predicted <= most * all);
        process.stdout.write(
          `carry: shapes, 1 record naming 1 ${stand} held field, ${name}, of each of ${rows} row(s): ${reserving.text}; ${rolled ? `its hold rolled back past Convex's limits, all ${logged} field(s) logged for the settle; ` : unfolded === 0 ? "" : `${unfolded} field(s) left unfolded, NOT all; `}wrote ${documents(written, rows)} (${all <= LIMITS.documentsWritten ? "within" : "PAST"} Convex's ${LIMITS.documentsWritten}), ${bytes} B (${(bytes / rows).toFixed(0)} a row, ${bytes <= LIMITS.bytesWritten ? "within" : "PAST"} Convex's ${LIMITS.bytesWritten}), ${rewritten} chunk document(s) written again, held back ${predicted} documents (${(predicted / all).toFixed(2)}x of what it wrote${stand === "started" || rolled ? "" : `, at most ${most.toFixed(2)}x`})\n`,
        );
      }
  for (const started of [false, true]) {
    const { first, second, after, before } = await new Carry(1, 2).siblings(started);
    const shown = (hits: ReadonlyMap<string, number>): string =>
      [...hits].map(([table, n]) => `${table} ${n}`).join(", ") || "none";
    process.stdout.write(
      `carry: siblings, two pushes of one ${started ? "started" : "unstarted"} held field each of one row from writers of their own: first reads ${first.reads} writes ${first.writes}, second reads ${second.reads} writes ${second.writes}; the second's reads the first's writes land in: ${shown(after)}; the first's the second's land in: ${shown(before)} (reported, not gated)\n`,
    );
  }
  process.stdout.write(`carry: ${held ? "within" : "past"} its bounds\n`);
  return held;
};

/** {@link Reruns} at 1 and 10 open held fields: a push naming one field runs again its chunks
 * answer alone and its writer's one markers read. */
const reruns = async (): Promise<boolean> => {
  let held = true;
  for (const fields of [1, 10]) {
    const { open, again, writer, read } = await new Carry(1, fields).reruns();
    held &&= again <= 1 && writer <= 1;
    process.stdout.write(
      `reruns: ${open} chunks answer(s) open for one writer, one push of it naming one field runs again ${again} of them (bound 1) and ${writer} markers read (bound 1); ${read.toFixed(1)} reads an answer\n`,
    );
  }
  return held;
};

/** {@link Replay.apart} at 1 and 10 rounds of each record: no push's read set meets another
 * push's writes, or its row's settle's writes of the other fields, beyond the application row,
 * which plain Convex's runs meet on too, and a push reads no more at 10 rounds of history than
 * twice what it reads at 1. */
const apart = async (): Promise<boolean> => {
  let held = true;
  for (const name of ["write", "edit", "put"] as const) {
    const each: number[] = [];
    for (const rounds of [1, 10]) {
      const ran = await new Replay(1).apart(rounds, name);
      const pushes = Math.max(1, ran.pushes);
      const total = [...ran.reads.values()].reduce((sum, n) => sum + n, 0);
      const outside = (counts: ReadonlyMap<string, number>): [string, number][] =>
        [...counts].filter(([at]) => !at.startsWith(`${App.TABLE}.`));
      held &&=
        ran.failure === undefined &&
        outside(ran.met).length === 0 &&
        outside(ran.settled).length === 0;
      each.push(total / pushes);
      const shown = (counts: ReadonlyMap<string, number> | [string, number][]): string =>
        [...counts].map(([at, n]) => `${at} ${(n / pushes).toFixed(2)}`).join(", ") || "none";
      process.stdout.write(
        `apart ${name}: ${rounds} round(s), ${ran.pushes} pushes of three devices' held fields of one row: ${(total / pushes).toFixed(2)} reads a push (${shown(ran.reads)}), writes a push (${shown(ran.writes)}); reads a push another push's writes land in: ${shown(ran.met)}, beyond the application row ${shown(outside(ran.met))}; the settle's of the other fields: ${shown(ran.settled)}, beyond the application row ${shown(outside(ran.settled))}${ran.failure === undefined ? "" : `; failed ${ran.failure.check}: ${ran.failure.message}`}\n`,
      );
    }
    const [one = 0, ten = 0] = each;
    held &&= ten <= 2 * one;
    process.stdout.write(
      `apart ${name}: reads a push ${one.toFixed(2)} at 1 round, ${ten.toFixed(2)} at 10 (${(ten / Math.max(one, 1)).toFixed(2)}x, bound 2x)\n`,
    );
  }
  return held;
};

const behind = async (): Promise<boolean> => {
  const { lines, held } = await Behind.lines();
  for (const line of lines) process.stdout.write(`${line}\n`);
  return held;
};

/** `large [texts...]`: the live `nested` check's `large` stage at each text size, 10 rows, 6
 * written, through the whole push path ({@link Replay.large}): per push, what crossed between
 * functions, what its transaction read, and what it hashed. */
const large = async (texts: readonly number[]): Promise<boolean> => {
  let held = true;
  for (const text of texts) {
    const hashed = new Hashed(text).open();
    const ran = await new Replay(1).large(text, 10, 6, hashed).finally(() => hashed.close());
    for (const { stand, crossed, read, hashed: spent } of ran.pushes) {
      const calls = [...crossed].sort(([, a], [, b]) => b.args + b.result - a.args - a.result);
      const total = calls.reduce((sum, [, each]) => sum + each.args + each.result, 0);
      process.stdout.write(
        `large ${text} ${stand}: crossed ${total} B in ${calls.reduce((sum, [, each]) => sum + each.calls, 0)} calls; read ${read.bytes} B in ${read.documents} documents; hashed ${spent.bytes} B, ${spent.wholes} input(s) of ${text} B or more\n`,
      );
      for (const [site, count] of [...spent.sites].sort(([, a], [, b]) => b - a))
        process.stdout.write(`large ${text} ${stand}:   hashed whole ${count}x at ${site}\n`);
      for (const [name, each] of calls.slice(0, 8))
        process.stdout.write(
          `large ${text} ${stand}:   ${name} x${each.calls}: args ${each.args} B, result ${each.result} B\n`,
        );
    }
    if (ran.failure !== undefined) {
      held = false;
      process.stdout.write(
        `large ${text}: ${ran.failure.check} at ${ran.failure.step}: ${ran.failure.message}\n`,
      );
    }
  }
  return held;
};

/** `holds`: what a call's hold of its records' held rows spends and where it crosses
 * ({@link Replay.holds}): records of a 12,000-character text on rows of their own or on one row,
 * at 1 and 10 records, pushed in one call against each in a push of its own (reported, not
 * gated); two records of 900,000-character texts on 4 and 2 rows whose holds together would
 * cross Convex's bytes written where each alone fits, which a call must answer both applied, its
 * hold logging the fields for the settle rather than failing the call, every row then holding
 * plain Convex's run of them and no settle's transaction past Convex's bytes written
 * (docs/spec/fields/log.yaml, Hold); and one such record on 4 rows beside a record inserting a
 * row whose rich text of that length the device writes as its field's log, every record applied. */
const holds = async (): Promise<boolean> => {
  let held = true;
  const said = (label: string, ran: Awaited<ReturnType<Replay["holds"]>>): void => {
    if (ran.failure !== undefined) {
      held = false;
      process.stdout.write(
        `holds ${label}: ${ran.failure.check} at ${ran.failure.step}: ${ran.failure.message}\n`,
      );
      return;
    }
    const calls = [...ran.crossed.values()].reduce((sum, n) => sum + n, 0);
    const answers = ran.pushes
      .map(({ answers, failed }) =>
        failed === undefined ? answers.join(", ") : `FAILED WHOLE: ${failed.slice(0, 160)}`,
      )
      .join(" | ");
    process.stdout.write(
      `holds ${label}: ${ran.pushes.length} push(es), ${calls} calls (chunks:hold ${ran.crossed.get("chunks:hold") ?? 0}, chunks:log ${ran.crossed.get("chunks:log") ?? 0}, fields:push ${ran.crossed.get("fields:push") ?? 0}); wrote ${ran.written.documents} documents, ${ran.written.bytes} B in the pushes answered; ${answers}; settled, every row as plain Convex's run leaves it, ${ran.jobs} settle job(s) for ${ran.logged} logged row(s), the most one wrote ${ran.settled} B (${ran.settled <= LIMITS.bytesWritten ? "within" : "PAST"} Convex's ${LIMITS.bytesWritten})\n`,
    );
  };
  for (const same of [false, true])
    for (const records of [1, 10])
      for (const alone of [false, true]) {
        if (records === 1 && alone) continue;
        const writes = Array.from({ length: records }, () => 1);
        said(
          `${records} record(s) of a 12,000-character text, ${same ? "one row" : "a row each"}, ${alone ? "each in a push of its own" : "one push"}`,
          await new Replay(1).holds(12_000, writes, alone, same),
        );
      }
  for (const [text, writes, alone, born] of [
    [900_000, [4, 2], false, 0],
    [900_000, [4, 2], true, 0],
    [36_000, [SPREAD], false, 0],
    [900_000, [4], false, 1],
  ] as const) {
    const ran = await new Replay(1).holds(text, writes, alone, false, born);
    said(
      `${writes.length} record(s) of ${text.toLocaleString("en-US")}-character texts on ${writes.join(" and ")} rows${born === 0 ? "" : ` and ${born} inserting a row of a rich text each`}, ${alone ? "each in a push of its own" : "one push"}`,
      ran,
    );
    held &&=
      ran.settled <= LIMITS.bytesWritten &&
      ran.written.bytes <= LIMITS.bytesWritten * ran.pushes.length &&
      ran.pushes.every(
        ({ answers, failed }) =>
          failed === undefined &&
          answers.length > 0 &&
          answers.every((answer, at) =>
            at < writes.length ? answer === "merge" || answer === "head" : answer === "none",
          ),
      );
  }
  process.stdout.write(`holds: ${held ? "within" : "past"} its bounds\n`);
  return held;
};

/** `admitted`: a device's directory row through its account's `Remove`, `Add` and `Reset`, as a
 * relay's `listed` subscription sees it ({@link Admission}). */
const admitted = async (): Promise<boolean> => {
  const admission = new Admission();
  const held = await admission.check();
  for (const line of admission.lines) process.stdout.write(`${line}\n`);
  return held;
};

/** `roomed`: the deployment's half of a room: marks, sources, Superseded, `moved` and a lease's read
 * set ({@link Roomed}). */
const roomed = async (): Promise<boolean> => {
  const room = new Roomed();
  const held = await room.check();
  for (const line of [...room.lines, ...room.costs]) process.stdout.write(`${line}\n`);
  return held;
};

/** `succeeded`: a successor root admitted only where its `Succeeds` states the log the
 * deployment holds, and keyed only naming the members that log named at its prefix
 * ({@link Successors}). */
const succeeded = async (): Promise<boolean> => {
  const successors = new Successors();
  const held = await successors.check();
  for (const line of successors.lines) process.stdout.write(`${line}\n`);
  let derived = true;
  for (const left of ["none", "other", "third", "stranger"] as const) {
    const successors = new Successors();
    derived &&= await successors.derived(left);
    for (const line of successors.lines) process.stdout.write(`${line}\n`);
  }
  return held && derived && (await reskip());
};

/** `reskip`: no re-append on a successor passes a `Remove` of a member it names
 * ({@link Successors.skipped}). */
const reskip = async (): Promise<boolean> => {
  const successors = new Successors();
  const held = await successors.skipped();
  for (const line of successors.lines) process.stdout.write(`${line}\n`);
  return held;
};

/** `removed`: the live `removed` check's last stage through the whole push path, the device's
 * write settled and not before a hosted run removes the field ({@link Replay.removed}). */
const removed = async (): Promise<boolean> => {
  let held = true;
  for (const stand of ["settled", "unsettled"] as const) {
    const replay = new Replay(1);
    const left = await replay.removed(stand);
    held &&= left.failure === undefined;
    process.stdout.write(
      `removed ${stand}: the row's key ${left.key}, the field renders ${left.render}: ${left.failure === undefined ? "held" : `${left.failure.check}: ${left.failure.message}`}\n`,
    );
    if (left.failure !== undefined)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
  }
  return held;
};

/** `split`: an editor's Enter, a block inserted and appended to another's held order by the id its
 * device minted, one record a call and two ({@link Replay.split}); then Enter, Backspace and Enter
 * in one run ({@link Replay.joined}), and a list of objects naming blocks by id relinked past a
 * respelled record in one run ({@link Replay.relinked}). */
const split = async (): Promise<boolean> => {
  let held = true;
  for (const splits of [1, 2]) {
    const replay = new Replay(1);
    const left = await replay.split(splits);
    held &&= left.failure === undefined;
    const tables = [...left.written].sort(([, a], [, b]) => b - a);
    const total = tables.reduce((sum, [, bytes]) => sum + bytes, 0);
    process.stdout.write(
      `split ${splits}: verdicts ${left.verdicts.join(" ")}, the block's order ${JSON.stringify(left.order)}; the push and its settle wrote ${total} B (${tables.map(([table, bytes]) => `${table} ${bytes}`).join(", ")}): ${left.failure === undefined ? "held" : `${left.failure.check}: ${left.failure.message}`}\n`,
    );
    if (left.failure !== undefined)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
  }
  const replay = new Replay(1);
  const joined = await replay.joined();
  held &&= joined.failure === undefined;
  process.stdout.write(
    `split joined: enter, backspace, enter: calls ${[...joined.crossed].map(([name, { calls }]) => `${name.split("/").pop() ?? name} ${calls}`).join(", ")}; verdicts ${joined.verdicts.join(" ")}, the block's order ${JSON.stringify(joined.order)}: ${joined.failure === undefined ? "held" : `${joined.failure.check}: ${joined.failure.message}`}\n`,
  );
  if (joined.failure !== undefined)
    for (const line of replay.lines) process.stdout.write(`${line}\n`);
  for (const anew of [false, true]) {
    const cells = new Replay(1);
    const relinked = await cells.relinked(anew);
    held &&= relinked.failure === undefined;
    process.stdout.write(
      `split relinked${anew ? " anew" : ""}: a cell pointed at a block its record inserts${anew ? ", written anew" : ""}, then at another with a cell appended: calls ${[...relinked.crossed].map(([name, { calls }]) => `${name.split("/").pop() ?? name} ${calls}`).join(", ")}; verdicts ${relinked.verdicts.join(" ")}, the cells ${JSON.stringify(relinked.order)}: ${relinked.failure === undefined ? "held" : `${relinked.failure.check}: ${relinked.failure.message}`}\n`,
    );
    if (relinked.failure !== undefined)
      for (const line of cells.lines) process.stdout.write(`${line}\n`);
  }
  return held;
};

/** `reset`: a contract rotation over a window holding a device push's adoption of a plain write,
 * then the text adopted twice more in one window ({@link Replay.reset}). */
const reset = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.reset();
  process.stdout.write(
    `reset: the reset left ${ran.left.size === 0 ? "no document a field keys" : [...ran.left].map(([table, docs]) => `${docs} ${table}`).join(", ")}, the text ${JSON.stringify(ran.body)}, the rich text ${JSON.stringify(ran.rich)}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  if (ran.failure !== undefined) for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return ran.failure === undefined && (await reminted());
};

/** `reset`'s list case: items two writers placed and one retracted, minted again by the reset,
 * and a device's write naming one by an `_id` read before it ({@link Replay.reminted}). */
const reminted = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.reminted();
  process.stdout.write(
    `reset list: _ids before ${JSON.stringify(ran.before)}, after ${JSON.stringify(ran.after)}, the offline write naming a pre-reset item: ${ran.stale}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  if (ran.failure !== undefined) for (const line of replay.lines) process.stdout.write(`${line}\n`);
  if (ran.failure !== undefined) return false;
  const blocked = new Replay(1);
  const blocks = await blocked.blocked();
  process.stdout.write(
    `reset blocks: _ids before ${JSON.stringify(blocks.before)}, after ${JSON.stringify(blocks.after)}, the write naming a pre-reset block: ${blocks.stale}: ${blocks.failure === undefined ? "held" : `${blocks.failure.check}: ${blocks.failure.message}`}\n`,
  );
  if (blocks.failure !== undefined)
    for (const line of blocked.lines) process.stdout.write(`${line}\n`);
  if (blocks.failure !== undefined) return false;
  let held = true;
  for (const [name, shape] of [
    ["reset eras", (replay: Replay) => replay.resets()],
    ["reset revived", (replay: Replay) => replay.revived()],
    ["reset imported", (replay: Replay) => replay.imported()],
    ["reset begun", (replay: Replay) => replay.begun()],
    ["reset parked", (replay: Replay) => replay.parked()],
    ["reset clocks", (replay: Replay) => replay.clocked()],
    ["reset refused", (replay: Replay) => replay.refused()],
  ] as const) {
    const replay = new Replay(1);
    const ran = await shape(replay);
    process.stdout.write(
      `${name}: ${ran.said}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
    );
    if (ran.failure !== undefined)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
    held &&= ran.failure === undefined;
  }
  return held;
};

/** `wedge`: a reset waiting on a settle whose write of the row the schema refuses, on a wedged
 * field, and on a rich text's settle the schema refuses: the reset ends, and the flipped write, the
 * wedged field's and the rich text's are each denied to their device ({@link Replay.wedge}). */
const wedge = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.wedge();
  process.stdout.write(
    `wedge: the identity answer denies ${JSON.stringify(ran.denied)}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return ran.failure === undefined;
};

/** `unwritten`: a record holding its row's text that reads until its metrics leave no index range,
 * its handler writing the text and not, first in a shared run before a plain edit and alone: each
 * applies ({@link Replay.unwritten}). */
const unwritten = async (): Promise<boolean> => {
  let held = true;
  for (const shared of [true, false])
    for (const write of [true, false]) {
      const replay = new Replay(1);
      const ran = await replay.unwritten(write, shared);
      const formed = ran.runs > 0 === shared;
      held &&= ran.failure === undefined && formed;
      process.stdout.write(
        `unwritten ${shared ? "shared" : "alone"} ${write ? "written" : "unwritten"}: ${ran.runs} run(s)${formed ? "" : shared ? " (NO shared run)" : " (a run formed)"}, answers ${ran.answers.join(", ")}, the text ${JSON.stringify(ran.body)}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
      );
      if (ran.failure !== undefined)
        for (const line of replay.lines) process.stdout.write(`${line}\n`);
    }
  return held;
};

/** `child`: a parent inserted, its number set or not, and a child naming it by its minted id, in
 * one call: each applies, the child reading the parent as the edit left it ({@link Replay.child}). */
const child = async (): Promise<boolean> => {
  let held = true;
  for (const between of [false, true]) {
    const replay = new Replay(1);
    const ran = await replay.child(between);
    held &&= ran.failure === undefined;
    process.stdout.write(
      `child ${between ? "ranked" : "inserted"}: ${ran.runs} run(s), answers ${ran.answers.join(", ")}, the child's n ${JSON.stringify(ran.n)}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
    );
    if (ran.failure !== undefined)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
  }
  return held;
};

/** `found`: a record leaving a held field it does not name as found, its push meeting a hosted
 * write of that field past its snapshot ({@link Replay.skipped}). */
const asFound = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.skipped();
  process.stdout.write(
    `found: answered ${ran.answer}, the hosted write wrote ${ran.wrote.join(", ")}, the push read ${ran.met.length === 0 ? "none of it" : ran.met.join(", ")}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  if (ran.failure !== undefined) for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return ran.failure === undefined;
};

/** `faulted`: a settle's write of a row showing a held field throwing a stale snapshot three times,
 * then an invariant, then a bug in its render before the write, none refusing the row's data
 * ({@link Replay.faulted}). */
const faulted = async (): Promise<boolean> => {
  let held = true;
  for (const fault of ["stale", "invariant", "bug"] as const) {
    const replay = new Replay(1);
    const ran = await replay.faulted(fault);
    held &&= ran.failure === undefined;
    process.stdout.write(
      `faulted ${fault}: thrown ${ran.thrown} time(s), ${ran.flipped} record(s) flipped, the row ${ran.wedged === undefined ? "not wedged" : `wedged ${ran.wedged}`}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
    );
    if (ran.failure !== undefined)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
  }
  return held;
};

/** `lagged`: a record leaving a held field it does not name as its row holds it, while a hosted
 * write of that field is logged and not folded, and past its snapshot ({@link Replay.lagged}). */
const lagged = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.lagged();
  process.stdout.write(
    `lagged: ${ran.logged} hosted row(s) unfolded, answered ${ran.answer}, the push read ${ran.met.length === 0 ? "none of a logged-only write" : ran.met.join(", ")}: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  if (ran.failure !== undefined) for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return ran.failure === undefined;
};

/** `wait`: a record whose row's backlog no push folds, answered `held`, waiting on its row's owed
 * key, then applied, refused for a backlog that did not shrink, or meeting its row gone
 * ({@link Replay.wait}). */
const wait = async (): Promise<boolean> => {
  const replay = new Replay(1);
  const ran = await replay.wait();
  for (const { name, answers, passes, spent } of ran.cases)
    process.stdout.write(
      `wait ${name}: answered ${answers.join(", then ")}; its row's key ${passes.join(", ") || "unanswered"}; ${spent}\n`,
    );
  process.stdout.write(
    `wait: ${ran.failure === undefined ? "held" : `${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  if (ran.failure !== undefined) for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return ran.failure === undefined;
};

/** `planted [device] [blocks]`: a tree a hosted run inserts, its parents named by index, read
 * back by `_id` and written under by a device ({@link Replay.planted}); `device`, the device
 * inserting it; `blocks`, a list the field log holds, read back by `_id`. */
const planted = async (
  by: "hosted" | "device" = "hosted",
  field: "nodes" | "blocks" = "nodes",
): Promise<boolean> => {
  const replay = new Replay(1);
  const left = await replay.planted(by, field);
  process.stdout.write(
    `planted ${by} ${field}: the row's ${JSON.stringify(left.nodes)}: ${left.failure === undefined ? "held" : `${left.failure.check}: ${left.failure.message}`}\n`,
  );
  if (left.failure !== undefined)
    for (const line of replay.lines) process.stdout.write(`${line}\n`);
  return left.failure === undefined;
};

/** `bulk [rows] [size] [batch]`: the live `reset` check's bulk seed through the whole push path,
 * the bytes each table took beside the texts' own ({@link Replay.bulk}), each field's within
 * {@link BULK} of them: a plain Convex insert of the same rows writes the rows alone. */
const bulk = async (rows: number, size: number, batch: number): Promise<boolean> => {
  const held = [];
  for (const field of ["body", "rich"] as const) held.push(await bulked(rows, size, batch, field));
  return held.every(Boolean);
};

/** The most a bulk insert writes, as a multiple of the bytes its rows hold. */
const BULK = 1.6;

const bulked = async (
  rows: number,
  size: number,
  batch: number,
  field: "body" | "rich",
): Promise<boolean> => {
  const ran = await new Replay(1).bulk(rows, size, batch, field);
  const data = rows * size;
  const total = [...ran.written.values()].reduce((sum, bytes) => sum + bytes, 0);
  const held = ran.failure === undefined && total <= BULK * data;
  process.stdout.write(
    `bulk ${field} ${rows} rows of ${size} B, ${batch} a push: wrote ${total} B, ${(total / data).toFixed(2)}x the texts' ${data} B (at most ${BULK.toFixed(2)}x): ${held ? "held" : "red"}${ran.failure === undefined ? "" : `; ${ran.failure.check}: ${ran.failure.message}`}\n`,
  );
  for (const [table, bytes] of [...ran.written].sort(([, a], [, b]) => b - a))
    process.stdout.write(`bulk ${field}   ${table}: ${bytes} B, ${(bytes / data).toFixed(2)}x\n`);
  return held;
};

/** `raw`: an operator's plain write of a held list, its item past half a document at the list's
 * head, past it, or none so large, then a device's append over it, each settled
 * ({@link Replay.raw}); with `said`, each place's log. */
const raw = async (seed: number, said: boolean): Promise<Tears> => {
  const raws = new Tears("raw");
  for (const place of ["small", "head", "tail"] as const) {
    const replay = new Replay(seed);
    const ran = await replay.raw(place);
    raws.add(seed, ran);
    if (said || ran.failure !== undefined || ran.torn.size > 0)
      for (const line of replay.lines) process.stdout.write(`${line}\n`);
  }
  return raws;
};

/** The `torn` (or `cut`) shape's reads of each class whose two fields differ, and the seeds they
 * came from, across a run's seeds. */
class Tears {
  readonly #classes = new Map<string, { reads: number; seeds: number[]; first: string }>();
  reads = 0;
  readonly failed = new Map<string, number[]>();

  constructor(
    private readonly name:
      | "torn"
      | "cut"
      | "pair"
      | "beyond"
      | "reads"
      | "away"
      | "trailed"
      | "beside"
      | "restore"
      | "forged"
      | "rewrite"
      | "rivals"
      | "stored"
      | "pins"
      | "whole"
      | "labeled"
      | "relabeled"
      | "raw" = "torn",
  ) {}

  add(seed: number, ran: Torn): void {
    this.reads += ran.reads;
    for (const [where, count] of ran.torn) {
      const held = this.#classes.get(where) ?? {
        reads: 0,
        seeds: [],
        first: `seed ${seed} ${ran.first.get(where) ?? ""}`,
      };
      held.reads += count;
      held.seeds.push(seed);
      this.#classes.set(where, held);
    }
    if (ran.failure === undefined) return;
    const key = shape(ran.failure);
    this.failed.set(key, [...(this.failed.get(key) ?? []), seed]);
  }

  get red(): boolean {
    return this.#classes.size > 0 || this.failed.size > 0;
  }

  get lines(): string[] {
    return [
      ...[...this.#classes].map(
        ([where, { reads, seeds, first }]) =>
          `${this.name} ${where}: ${reads} read(s) over ${seeds.length} seed(s): ${seeds.slice(0, 12).join(" ")}; first ${first}`,
      ),
      ...[...this.failed].map(
        ([key, seeds]) =>
          `${this.name} failed ${key}: ${seeds.length} seed(s): ${seeds.slice(0, 12).join(" ")}`,
      ),
      `${this.name}: ${this.reads} read(s), ${this.#classes.size} torn class(es), ${this.failed.size} failure class(es)`,
    ];
  }
}

const main = async (args: readonly string[]): Promise<number> => {
  const began = performance.now();
  if (args[0] === "large")
    return (await large(
      args
        .slice(1)
        .map(Number)
        .filter((text) => text > 0),
    ))
      ? 0
      : 1;
  if (args[0] === "carry") return (await carry()) ? 0 : 1;
  if (args[0] === "reruns") return (await reruns()) ? 0 : 1;
  if (args[0] === "apart") return (await apart()) ? 0 : 1;
  if (args[0] === "behind") return (await behind()) ? 0 : 1;
  if (args[0] === "removed") return (await removed()) ? 0 : 1;
  if (args[0] === "admitted") return (await admitted()) ? 0 : 1;
  if (args[0] === "roomed") return (await roomed()) ? 0 : 1;
  if (args[0] === "succeeded") return (await succeeded()) ? 0 : 1;
  if (args[0] === "reskip") return (await reskip()) ? 0 : 1;
  if (args[0] === "holds") return (await holds()) ? 0 : 1;
  if (args[0] === "split") return (await split()) ? 0 : 1;
  if (args[0] === "rooms") return new Rooms(args[1] ?? "").check() ? 0 : 1;
  if (
    args[0] === "growth" &&
    (args[2] === "answered" || args[2] === "args" || args[2] === "judged" || args[1] === "labels")
  ) {
    let red = 0;
    await (
      args[1] === "labels" ? Growth.labels : args[2] === "judged" ? Growth.judged : Growth.answered
    )(
      (found) => {
        red += 1;
        process.stdout.write(`${Growth.line(found)}\n`);
      },
      (line) => process.stdout.write(`${line}\n`),
    );
    return red === 0 ? 0 : 1;
  }
  if (args[0] === "reset") return (await reset()) ? 0 : 1;
  if (args[0] === "raw") {
    const raws = await raw(Number(args[1] ?? 1), true);
    for (const line of raws.lines) process.stdout.write(`${line}\n`);
    return raws.red ? 1 : 0;
  }
  if (args[0] === "wedge") return (await wedge()) ? 0 : 1;
  if (args[0] === "unwritten") return (await unwritten()) ? 0 : 1;
  if (args[0] === "child") return (await child()) ? 0 : 1;
  if (args[0] === "found") return (await asFound()) ? 0 : 1;
  if (args[0] === "lagged") return (await lagged()) ? 0 : 1;
  if (args[0] === "wait") return (await wait()) ? 0 : 1;
  if (args[0] === "faulted") return (await faulted()) ? 0 : 1;
  if (args[0] === "planted")
    return (await planted(
      args.includes("device") ? "device" : "hosted",
      args.includes("blocks") ? "blocks" : "nodes",
    ))
      ? 0
      : 1;
  if (args[0] === "bulk")
    return (await bulk(Number(args[1] ?? 20), Number(args[2] ?? 125_829), Number(args[3] ?? 10)))
      ? 0
      : 1;
  if (args[0] === "growth" && FIELDED.some(([kind]) => args[1] === "fielded" || args[1] === kind)) {
    let red = 0;
    const said = (line: string) =>
      process.stdout.write(`${line}
`);
    const { failed } = await Growth.fielded((found) => {
      red += 1;
      said(Growth.line(found));
    }, said);
    return red + failed === 0 ? 0 : 1;
  }
  if (args[0] === "growth") {
    const kinds = KINDS.filter((kind) => args[1] === undefined || args[1] === kind);
    const axes = AXES.map(([axis]) => axis).filter(
      (axis) => args[2] === undefined || args[2] === axis,
    );
    return (await Growth.sweep(kinds, axes, (line) => process.stdout.write(`${line}\n`))) ? 0 : 1;
  }
  const cpu = process.cpuUsage();
  if (args[0] === "replay") {
    const parsed: unknown = JSON.parse(args[1] ?? "{}");
    const history = Histories.decode(parsed);
    if (history === undefined) {
      process.stdout.write("replay: not a history\n");
      return 2;
    }
    const logged = new System(history, true);
    const ran = await logged.run();
    process.stdout.write(
      [
        `replay: ${ran.failure === undefined ? "pass" : `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`}`,
        ...logged.lines,
        "",
      ].join("\n"),
    );
    return ran.failure === undefined ? 0 : 1;
  }
  if (
    args[0] === "torn" ||
    args[0] === "cut" ||
    args[0] === "pair" ||
    args[0] === "beyond" ||
    args[0] === "reads" ||
    args[0] === "away" ||
    args[0] === "trailed" ||
    args[0] === "beside" ||
    args[0] === "restore" ||
    args[0] === "forged" ||
    args[0] === "rewrite" ||
    args[0] === "rivals" ||
    args[0] === "stored" ||
    args[0] === "pins" ||
    args[0] === "whole" ||
    args[0] === "labeled" ||
    args[0] === "relabeled"
  ) {
    const seed = Number(args[1] ?? 1);
    const replay = new Replay(seed);
    const ran =
      args[0] === "cut"
        ? await replay.cut()
        : args[0] === "pair"
          ? await replay.pair()
          : args[0] === "beyond"
            ? await replay.beyond()
            : args[0] === "reads"
              ? await replay.reads()
              : args[0] === "away"
                ? await replay.away()
                : args[0] === "trailed"
                  ? await replay.trailed()
                  : args[0] === "beside"
                    ? await replay.beside()
                    : args[0] === "restore"
                      ? await replay.restore()
                      : args[0] === "forged"
                        ? await replay.restore(true)
                        : args[0] === "rewrite"
                          ? await replay.rewrite()
                          : args[0] === "rivals"
                            ? await replay.rivals()
                            : args[0] === "stored"
                              ? await replay.stored()
                              : args[0] === "pins"
                                ? await replay.pins()
                                : args[0] === "whole"
                                  ? await replay.whole()
                                  : args[0] === "labeled"
                                    ? await replay.labeled()
                                    : args[0] === "relabeled"
                                      ? await replay.labeled("relabel")
                                      : await replay.torn();
    const tears = new Tears(args[0]);
    tears.add(seed, ran);
    process.stdout.write(
      [
        ...tears.lines,
        ...(ran.failure === undefined
          ? []
          : [
              `${args[0]} seed ${seed}: ${ran.failure.check} at round ${ran.failure.step}: ${ran.failure.message}`,
            ]),
        ...replay.lines,
        "",
      ].join("\n"),
    );
    return tears.red ? 1 : 0;
  }
  if (args[0] === "heads") {
    let held = true;
    for (const f of [1, 4, 16]) {
      const ran = await new Replay(1).heads(f);
      held &&= ran.failure === undefined;
      const line = (what: string, { ranges, documents }: Settled): string =>
        `heads f=${f} ${what}: ${ranges} index ranges, ${documents} documents read`;
      process.stdout.write(
        `${[line("alone", ran.alone), line("walked", ran.walked), `heads f=${f} views: ${ran.views}`, ...(ran.failure === undefined ? [] : [`heads f=${f} failed: ${ran.failure.message}`])].join("\n")}\n`,
      );
    }
    return held ? 0 : 1;
  }
  if (args[0] === "seeks") {
    let held = true;
    for (const [f, texts] of [1, 4, 8].flatMap((f) => [[f, false] as const, [f, true] as const])) {
      const ran = await new Replay(1).seeks(f, texts);
      held &&= ran.failure === undefined;
      const kind = texts ? "held" : "rich";
      const line = (what: string, { jobs, ranges, documents, written }: Settled): string =>
        `seeks ${kind} f=${f} ${what}: ${jobs} job(s), ${ranges} index ranges, ${documents} documents read, ${written} written`;
      process.stdout.write(
        `${[line("one field moved", ran.one), line("every field moved", ran.all), ...(ran.failure === undefined ? [] : [`seeks f=${f}: ${ran.failure.check}: ${ran.failure.message}`])].join("\n")}\n`,
      );
    }
    return held ? 0 : 1;
  }
  if (args[0] === "calls") {
    const replay = new Replay(Number(args[1] ?? 1));
    const ran = await replay.run();
    process.stdout.write(
      [
        `calls seed ${args[1] ?? 1}: ${ran.calls} calls, ${ran.records} records ${JSON.stringify(ran.outcomes)}, ${ran.flipped} flipped: ${ran.failure === undefined ? "pass" : `${ran.failure.check} at call ${ran.failure.step}: ${ran.failure.message}`}`,
        ...replay.lines,
        "",
      ].join("\n"),
    );
    return ran.failure === undefined ? 0 : 1;
  }
  if (args[0] === "seed") {
    const history = drawn(Number(args[1] ?? 1));
    const ran = await new System(history).run();
    process.stdout.write(
      `seed ${history.seed}: kind ${history.kind}, size ${history.size}, ${history.devices} devices, ${history.steps.length} steps: ${ran.failure === undefined ? "pass" : `${ran.failure.check} at step ${ran.failure.step}: ${ran.failure.message}`}\n`,
    );
    await report(history, began);
    return ran.failure === undefined ? 0 : 1;
  }
  const count = Number(args[0] ?? 200);
  const from = Number(args[1] ?? 1);
  const all = args.includes("all");
  const failures = new Map<string, number[]>();
  let runs = 0;
  let commits = 0;
  let firstAt: number | undefined;
  let played = 0;
  let flipped = 0;
  const tears = new Tears();
  const cuts = new Tears("cut");
  const pairs = new Tears("pair");
  pairs.add(from, await new Replay(from).pair());
  const beyonds = new Tears("beyond");
  beyonds.add(from, await new Replay(from).beyond());
  const read = new Tears("reads");
  read.add(from, await new Replay(from).reads());
  const aways = new Tears("away");
  aways.add(from, await new Replay(from).away());
  const trails = new Tears("trailed");
  trails.add(from, await new Replay(from).trailed());
  const besides = new Tears("beside");
  besides.add(from, await new Replay(from).beside());
  const restores = new Tears("restore");
  restores.add(from, await new Replay(from).restore());
  const forgeries = new Tears("forged");
  forgeries.add(from, await new Replay(from).restore(true));
  const rewrites = new Tears("rewrite");
  rewrites.add(from, await new Replay(from).rewrite());
  const rivals = new Tears("rivals");
  rivals.add(from, await new Replay(from).rivals());
  const stores = new Tears("stored");
  stores.add(from, await new Replay(from).stored());
  const pinning = new Tears("pins");
  pinning.add(from, await new Replay(from).pins());
  const wholes = new Tears("whole");
  wholes.add(from, await new Replay(from).whole());
  const labels = new Tears("labeled");
  labels.add(from, await new Replay(from).labeled());
  const relabels = new Tears("relabeled");
  relabels.add(from, await new Replay(from).labeled("relabel"));
  const raws = await raw(from, false);
  for (let seed = from; seed < from + count; seed += 1) {
    tears.add(seed, await new Replay(seed).torn());
    cuts.add(seed, await new Replay(seed).cut());
    const playing = performance.now();
    const replay = new Replay(seed);
    const calls = await replay.run();
    played += performance.now() - playing;
    flipped += calls.flipped;
    if (calls.failure !== undefined) {
      const key = `calls ${shape(calls.failure)}`;
      const seen = failures.get(key);
      if (seen === undefined) {
        failures.set(key, [seed]);
        firstAt ??= performance.now() - began;
        process.stdout.write(
          [
            `calls seed ${seed}: ${calls.failure.check} at call ${calls.failure.step}: ${calls.failure.message}`,
            ...replay.lines,
            "",
          ].join("\n"),
        );
        if (!all) break;
      } else seen.push(seed);
    }
    for (const cost of calls.costs) {
      const key = `calls ${costed(cost)}`;
      const seen = failures.get(key);
      if (seen !== undefined) {
        if (!seen.includes(seed)) seen.push(seed);
        continue;
      }
      failures.set(key, [seed]);
      if (LISTED.has(key)) continue;
      firstAt ??= performance.now() - began;
      await replayed(seed, key);
    }
    const history = drawn(seed);
    const ran = await new System(history).run();
    runs += 1;
    commits += ran.commits;
    for (const cost of ran.costs) {
      const key = costed(cost);
      const seen = failures.get(key);
      if (seen !== undefined) {
        if (!seen.includes(seed)) seen.push(seed);
        continue;
      }
      failures.set(key, [seed]);
      if (LISTED.has(key)) continue;
      firstAt ??= performance.now() - began;
      process.stdout.write(`seed ${seed}: ${cost.check}: ${cost.message}\n`);
      await report(history, began, key);
    }
    if (ran.failure === undefined) continue;
    const key = classed(history, ran.failure);
    const seen = failures.get(key);
    if (seen !== undefined) {
      seen.push(seed);
      continue;
    }
    failures.set(key, [seed]);
    if (LISTED.has(key)) continue;
    firstAt ??= performance.now() - began;
    process.stdout.write(
      `seed ${seed} (${history.kind}, size ${history.size}): ${ran.failure.check} at step ${ran.failure.step}/${history.steps.length}: ${ran.failure.message} [${seconds(performance.now() - began)} from start, history ${runs}]\n`,
    );
    await report(history, began);
    if (!all) break;
  }
  const wall = performance.now() - began;
  const used = process.cpuUsage(cpu);
  for (const [key, seeds] of failures)
    process.stdout.write(
      `class ${LISTED.has(key) ? `RED (listed, owner ${LISTED.get(key)?.owner ?? ""}) ` : ""}${key}: ${seeds.length} seed(s): ${seeds.slice(0, 12).join(" ")}\n`,
    );
  const gone = [...LISTED].filter(
    ([key, { seed }]) =>
      seed >= from && seed < from + count && failures.get(key)?.includes(seed) !== true,
  );
  for (const [key, { owner, seed }] of gone)
    process.stdout.write(
      `class RED ${key} (seed ${seed}, owner ${owner}) is no longer red: delete its row in bench/oracle/reds.json\n`,
    );
  const unlisted = [...failures.keys()].filter((key) => !LISTED.has(key)).length;
  process.stdout.write(
    `oracle: ${runs} histories, ${commits} commits, ${unlisted} failure class(es), ${failures.size - unlisted} listed; wall ${seconds(wall)}, CPU ${seconds((used.user + used.system) / 1000)}; ${(runs / (wall / 1000)).toFixed(1)} histories/s; first failure ${firstAt === undefined ? "none" : seconds(firstAt)}\n`,
  );
  process.stdout.write(
    `calls: ${runs} histories of application calls, ${seconds(played)} (${(played / Math.max(runs, 1)).toFixed(1)} ms a seed); ${flipped} record(s) answered applied a fold then flipped\n`,
  );
  for (const line of [
    ...tears.lines,
    ...cuts.lines,
    ...pairs.lines,
    ...beyonds.lines,
    ...read.lines,
    ...aways.lines,
    ...trails.lines,
    ...besides.lines,
    ...restores.lines,
    ...forgeries.lines,
    ...rewrites.lines,
    ...rivals.lines,
    ...stores.lines,
    ...pinning.lines,
    ...wholes.lines,
    ...labels.lines,
    ...relabels.lines,
    ...raws.lines,
  ])
    process.stdout.write(`${line}\n`);
  const carried = await carry();
  const rerun = await reruns();
  const aparted = await apart();
  const behinds = await behind();
  const removal = await removed();
  const admission = await admitted();
  const roomHeld = await roomed();
  const successions = await succeeded();
  const holding = await holds();
  const plant =
    (await planted()) &&
    (await planted("device")) &&
    (await planted("hosted", "blocks")) &&
    (await planted("device", "blocks"));
  const splits = await split();
  const rotated = await reset();
  const wedged = await wedge();
  const unwrote = await unwritten();
  const skip = await asFound();
  const children = await child();
  const lags = await lagged();
  const waits = await wait();
  const faults = await faulted();
  const grown = await Growth.sweep(undefined, undefined, (line) =>
    process.stdout.write(`${line}\n`),
  );
  return unlisted === 0 &&
    gone.length === 0 &&
    !tears.red &&
    !cuts.red &&
    !pairs.red &&
    !beyonds.red &&
    !read.red &&
    !aways.red &&
    !trails.red &&
    !besides.red &&
    !restores.red &&
    !forgeries.red &&
    !rewrites.red &&
    !rivals.red &&
    !stores.red &&
    !pinning.red &&
    !wholes.red &&
    !labels.red &&
    !relabels.red &&
    !raws.red &&
    carried &&
    rerun &&
    aparted &&
    behinds &&
    removal &&
    admission &&
    roomHeld &&
    successions &&
    holding &&
    plant &&
    splits &&
    rotated &&
    wedged &&
    unwrote &&
    skip &&
    children &&
    lags &&
    waits &&
    faults &&
    grown
    ? 0
    : 1;
};

process.exitCode = await main(process.argv.slice(2));

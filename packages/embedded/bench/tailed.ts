import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { record } from "../src/lib/record";
import { Paged } from "../src/server/paged";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Tail } from "../../../docs/spec/fields/feeds.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const pull = makeFunctionReference<"query">("embedded:pull");

const EDITS = 4;

type Json = Record<string, unknown>;
type Follow = { field: string; cursor: Json | null; own?: string; behind?: true };

interface Asked {
  case: string;
  holds: boolean;
  changes: number;
  tails: { field: string; rows: number; more: boolean; cursor: string }[];
  bytes: number;
}

/**
 * The `tailed` product check: {@link Tail} through `embedded:pull` alone, on a `notes:pair` page
 * returning one note whose rich body is edited and reading another; it writes
 * `PREFIX.backend.SCALE.tailed.json`. The followed field is a rich text, which the field log holds:
 * a held field (`e.text`) has no log, so no device follows it (fields/merge.yaml, Unlogged).
 */
export class TailedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "tailed");
    verdict.watch();
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const [first, second] = (await hosted.mutation(seed, {
      run,
      count: 2,
    })) as GenericId<"notes">[];
    if (first === undefined || second === undefined)
      throw new Error("tailed: the seed made no two notes");
    for (let at = 0; at < EDITS; at += 1)
      await hosted.mutation(edit, { id: first, pos: 0, remove: 0, text: `${at} ` });

    stage = "open";
    const opened = record(
      await hosted.query(pull, {
        request: {
          kind: "open",
          functionName: "notes:pair",
          args: { run },
        },
      }),
    );
    const [page] = TailedCheck.items(opened?.pages);
    const [input] = TailedCheck.items(opened?.spans);
    if (page === undefined || input === undefined)
      throw new Error(`tailed: the open answered ${JSON.stringify(opened).slice(0, 200)}`);
    const { dirty: _dirty, ...span } = input;
    const result = typeof page.resultHash === "string" ? { result: page.resultHash } : {};
    const returned = Lineage.ref("notes", first, "body");
    const unreturned = Lineage.ref("notes", second, "body");

    const read = async (name: string, known: ArrayBuffer, follows?: Follow[]) => {
      stage = name;
      const answer = record(
        await hosted.query(pull, {
          request: {
            kind: "rows",
            ...span,
            known,
            ...result,
            ...(follows === undefined ? {} : { follows }),
          },
        }),
      );
      const asked: Asked = {
        case: name,
        holds: answer?.holds === true,
        changes: TailedCheck.changes(answer).length,
        tails: TailedCheck.items(answer?.tails).map((tail) => ({
          field: String(tail.field),
          rows: TailedCheck.items(tail.rows).length,
          more: tail.more === true,
          cursor: TailedCheck.text(tail.cursor),
        })),
        bytes: TailedCheck.text(answer).length,
      };
      return { answer, asked };
    };

    const cases: Asked[] = [];
    const prints = (await read("prints", new ArrayBuffer(0))).answer?.fingerprints;
    if (!(prints instanceof ArrayBuffer)) throw new Error("tailed: no fingerprints answered");
    const held = (name: string, follows?: Follow[]) => read(name, prints, follows);

    const plain = await held("held, no follows");
    cases.push(plain.asked);
    if (!plain.asked.holds) failures.push("held, no follows: the read did not answer holds");

    const standing = await held("held, followed", [{ field: returned, cursor: null }]);
    cases.push(standing.asked);
    if (!standing.asked.holds)
      failures.push("held, followed and not behind: the read did not answer holds");

    const behind = await held("held, behind", [{ field: returned, cursor: null, behind: true }]);
    cases.push(behind.asked);
    const [tail] = TailedCheck.items(behind.answer?.tails);
    const logged = TailedCheck.items(tail?.rows).length;
    if (tail?.field !== returned || logged < EDITS || tail.more !== false)
      failures.push(
        `held, behind: the tail answered ${JSON.stringify(behind.asked.tails)}, not the body's ${EDITS} edits or more`,
      );

    const cursor = record(tail?.cursor) ?? null;
    const caught = await held("held, caught up", [{ field: returned, cursor, behind: true }]);
    cases.push(caught.asked);
    const [after] = caught.asked.tails;
    if (after === undefined || after.rows !== 0 || after.more)
      failures.push(`caught up: the tail answered ${JSON.stringify(caught.asked.tails)}`);

    const unheld = await read("unheld", new ArrayBuffer(0), [{ field: returned, cursor: null }]);
    cases.push(unheld.asked);
    if (unheld.asked.changes === 0 || unheld.asked.tails[0]?.rows !== logged)
      failures.push(
        `unheld: ${unheld.asked.changes} changes and tails ${JSON.stringify(unheld.asked.tails)}`,
      );

    const [change] = TailedCheck.changes(unheld.answer);
    const [cap] = TailedCheck.items(change?.caps);
    const [carried] = TailedCheck.items(unheld.answer?.tails);
    if (typeof carried?.upTo !== "bigint" || carried.upTo !== cap?.upTo)
      failures.push(
        `unheld: the tail's upTo ${TailedCheck.text(carried?.upTo)} is not its row's capability bound ${TailedCheck.text(cap?.upTo)}`,
      );

    const own = "0123456789abcdef0123456789abcdef";
    const owed = await held("held, own", [{ field: returned, cursor, own }]);
    cases.push(owed.asked);
    const [shown] = TailedCheck.items(owed.answer?.tails);
    if (shown?.field !== returned || typeof shown.shown !== "number" || shown.more !== false)
      failures.push(`held, own: the tail answered ${TailedCheck.text(shown)}, no shown`);

    const foreign = Lineage.ref("notes", first, "run");
    const withheld = await held("withheld and unlisted", [
      { field: unreturned, cursor: null, behind: true },
      { field: foreign, cursor: null, behind: true },
    ]);
    cases.push(withheld.asked);
    if (!withheld.asked.holds || withheld.asked.tails.length > 0)
      failures.push(
        `withheld: a field the run did not return answered ${JSON.stringify(withheld.asked.tails)}`,
      );

    clearTimeout(guard);
    for (const asked of cases) console.log(`tailed: ${JSON.stringify(asked)}`);
    for (const failure of failures) console.error(`tailed: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.tailed.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(
        path,
        JSON.stringify(
          {
            browser: "node",
            rows: [],
            cases,
            check: {
              pass: failures.length === 0,
              failures,
              root: "not exposed by the product",
              lost: 0,
              intended: { heads: 0, rejected: 0 },
              happened: { heads: 0, rejected: 0 },
              cascade: { count: 0, records: 0, fraction: 0 },
              devices: [],
            },
          },
          null,
          2,
        ),
      );
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  private static text(value: unknown): string {
    return JSON.stringify(value ?? null, (_, held: unknown) =>
      typeof held === "bigint"
        ? held.toString()
        : held instanceof ArrayBuffer
          ? held.byteLength
          : held,
    );
  }

  /** A `rows` answer's changes, which it sends as {@link Paged} pages. */
  private static changes(answer: Json | undefined): Json[] {
    const pages = answer?.changes;
    return Array.isArray(pages)
      ? TailedCheck.items(Paged.decode(pages.filter((page) => Array.isArray(page))))
      : [];
  }

  private static items(value: unknown): Json[] {
    return Array.isArray(value) ? value.map(record).filter((item) => item !== undefined) : [];
  }
}

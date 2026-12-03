import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { LIMITS } from "../src/lib/limits";
import { record } from "../src/lib/record";
import { Calls } from "./linear/convex/calls";
import { Marks } from "./marks";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Snapshot } from "../../../docs/spec/fields/log.yaml";
import type { Seated, Serial } from "../../../docs/spec/mutations/nested.yaml";
import type { Made, Replicas, Stored } from "../../../docs/spec/mutations/revisions.yaml";

const seed = makeFunctionReference<"mutation">("nests:seed");
const list = makeFunctionReference<"query">("nests:list");
const got = makeFunctionReference<"mutation">("joined:got");
const unread = makeFunctionReference<"mutation">("joined:unread");
const revised = makeFunctionReference<"mutation">("joined:revised");
const saved = makeFunctionReference<"mutation">("joined:saved");
const swapped = makeFunctionReference<"mutation">("joined:swapped");
const held = makeFunctionReference<"query">("joined:held");
const denied = makeFunctionReference<"mutation">("joined:denied");
const rejoined = makeFunctionReference<"mutation">("joined:rejoined");
const reversed = makeFunctionReference<"mutation">("joined:reversed");
const counted = makeFunctionReference<"query">("joined:counted");
const returned = makeFunctionReference<"query">("joined:listed");
const flag = makeFunctionReference<"mutation">("notes:flag");
/** The bytes of the `depth` stage's binary row, whose JSON would pass a document's bytes. */
const BYTES = 800_000;
const PUSHED = "_reference/childComponent/embedded/fields/push";

type Nest = { _id: GenericId<"nests">; n: number; body: string; spent?: unknown };

/** An object nested `levels` levels deep, `tag` at its bottom. */
function nest(levels: number, tag: string): Value {
  let value: Value = { tag };
  for (let level = 1; level < levels; level++) value = { a: value };
  return value;
}

/**
 * The `joined` product check, against the private backend `run.ts --race product` deployed the
 * bench's application to, with one device on the addon in this process:
 *
 * 1. `got`: the documents the push of a record whose run reads a row it names by `get` before
 *    writing it had read once its `fields/push` call returned, beside `unread`'s, the same write
 *    with no read ({@link Snapshot}), reported.
 * 2. `revised`: a revision checkpoint taken while a nested call writing its row is pending is
 *    taken after that call on the deployment as on the device, so the record lands ({@link Serial}).
 * 3. `depth`: a row nested 16 levels and one holding `BYTES` bytes, legal in plain Convex, keep
 *    their history: `saved` creates a revision of each, `swapped` restores it over another value,
 *    retaining that one, and every record applies; a revision of a row within its keys of a document's bytes is refused
 *    `EMBEDDED_INADMISSIBLE` `limitExceeded` with nothing written ({@link Stored}).
 * 4. `rejoined`: a write of `BYTES` bytes the deployment refuses, restored by a record whose run
 *    first makes a nested call, which carries the refused revision, applies and lands the
 *    bytes ({@link Seated}).
 * 5. `reversed`: a record inserting two rows and taking a revision of each, which the deployment's
 *    run takes in the other order, applies, and the device, holding a query that returns them
 *    ({@link Replicas}), keeps both revisions, read offline ({@link Made}).
 *
 * It writes `PREFIX.backend.SCALE.joined.json` and exits 1 when red.
 */
export class JoinedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "joined");
    if (out === undefined) verdict.fail("the check reads the function log beside its report");
    const guard = setTimeout(() => verdict.fail("the check stalled past its guard"), guardMs);
    const started = performance.now();
    const failures: string[] = [];
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `joined-${crypto.randomUUID().slice(0, 8)}.db`), url);
    await device.open(true);
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const bounded = <T>(wait: Promise<T>) =>
      Promise.race([wait, new Promise<undefined>((resolve) => setTimeout(resolve, settleMs))]);

    const run = `joined-${crypto.randomUUID().slice(0, 8)}`;
    await hosted.mutation(seed, { run, from: 0, count: 7, body: "a" });
    const rows =
      (await bounded(device.hold<Nest[]>(list, { run }, (held) => held.length === 7))) ?? [];
    await bounded(device.idle());

    /** The documents the push of `fixture` from `since` had read once its `fields/push` returned. */
    const read = async (since: number, fixture: string): Promise<number | undefined> => {
      await marks.fence(hosted);
      let documents: number | undefined;
      for (const event of marks.lines(since)) {
        if (event.identifier !== "embedded:push") continue;
        const logged = (Array.isArray(event.logLines) ? event.logLines : []).flatMap((line) => {
          const messages = record(line)?.messages;
          return Array.isArray(messages)
            ? [messages.map((part) => String(part).replace(/^'|'$/g, ""))]
            : [];
        });
        if (!logged.some((parts) => parts.some((part) => part.endsWith(`/${fixture}`)))) continue;
        const pushed = logged.find((parts) => parts[0] === Calls.MARK && parts[2] === PUSHED);
        if (pushed !== undefined) documents = Number(pushed[8]);
      }
      return documents;
    };
    const spent = async (
      fixture: string,
      reference: FunctionReference<"mutation">,
      args: Record<string, Value>,
    ) => {
      const since = await marks.fence(hosted);
      await device.mutation(reference, args);
      await bounded(device.idle());
      return await read(since, fixture);
    };

    const [first, second, third, fourth, fifth, sixth, seventh] = rows;
    if (
      first === undefined ||
      second === undefined ||
      third === undefined ||
      fourth === undefined ||
      fifth === undefined ||
      sixth === undefined ||
      seventh === undefined
    )
      verdict.fail(`the device holds ${rows.length} of the run's 7 rows`);
    const snapshot = {
      got: await spent("joined:got", got, { id: first._id }),
      unread: await spent("joined:unread", unread, { id: second._id, body: "a!" }),
    };
    console.log(`joined: documents read by the push ${JSON.stringify(snapshot)}`);
    if (snapshot.got === undefined || snapshot.unread === undefined)
      failures.push("got: the function log holds no fields/push line of the fixtures' pushes");

    const before = device.pushes.error;
    try {
      await device.mutation(revised, { id: third._id });
    } catch (error) {
      failures.push(`revised: the device's run threw ${String(error).slice(0, 400)}`);
    }
    await bounded(device.idle());
    const there: Nest[] = await hosted.query(list, { run });
    const ordered = {
      body: there.find(({ n }) => n === 2)?.body,
      refusal: device.pushes.error === before ? undefined : device.pushes.error,
    };
    console.log(`joined: revised ${JSON.stringify(ordered)}`);
    if (ordered.body !== "revised" || ordered.refusal !== undefined)
      failures.push(
        `revised: the deployment holds ${ordered.body} and the record was refused ${ordered.refusal}`,
      );

    const near = LIMITS.documentBytes - 256;
    const depth: Record<string, unknown> = {};
    for (const [name, row, value] of [
      ["nested", fourth, (tag: string) => ({ spent: nest(LIMITS.documentNesting - 1, tag) })],
      ["large", fifth, (tag: string) => ({ spent: `${tag}${"x".repeat(near)}` })],
      [
        "bytes",
        sixth,
        (tag: string) => ({ spent: new TextEncoder().encode(tag.repeat(BYTES)).buffer }),
      ],
    ] as const) {
      const outcomes: Array<{
        fixture: string;
        thrown?: string;
        outcome?: string;
        code?: string;
        refusal?: string;
      }> = [];
      const settledBefore = device.settled.length;
      const attempt = async (fixture: string, call: () => Promise<unknown>) => {
        try {
          const answer = await call();
          outcomes.push({ fixture });
          return answer;
        } catch (error) {
          const thrown = record(error);
          const { code, refusal } = record(thrown?.data) ?? thrown ?? {};
          outcomes.push({
            fixture,
            thrown: String(error).slice(0, 200),
            ...(typeof code === "string" ? { code } : {}),
            ...(typeof refusal === "string" ? { refusal } : {}),
          });
          return undefined;
        }
      };
      const revId = await attempt("saved", () =>
        device.mutation(saved, { id: row._id, value: value("a").spent }),
      );
      if (typeof revId === "string")
        await attempt("swapped", () =>
          device.mutation(swapped, { id: row._id, value: value("b").spent, revId }),
        );
      await bounded(device.idle());
      for (const event of device.settled.slice(settledBefore)) {
        const fixture = String(event.function).split(":").at(-1) ?? "";
        const at = outcomes.find((outcome) => outcome.fixture === fixture && !outcome.outcome);
        if (at !== undefined) {
          at.outcome = String(event.outcome);
          if (event.code !== undefined) at.code = String(event.code);
        }
      }
      const stored: unknown = await hosted.query(held, { id: row._id });
      const refusals = outcomes.filter(
        (outcome) => outcome.thrown !== undefined || outcome.outcome !== "applied",
      );
      depth[name] = { outcomes, refusals: refusals.length, stored };
      const kept =
        name !== "large"
          ? refusals.length === 0 &&
            outcomes.length === 2 &&
            Array.isArray(stored) &&
            stored.length >= 2
          : refusals.length === 1 &&
            refusals[0]?.code === "EMBEDDED_INADMISSIBLE" &&
            refusals[0].refusal === "limitExceeded" &&
            Array.isArray(stored) &&
            stored.length === 0;
      if (!kept) failures.push(`depth: ${name} ${JSON.stringify({ outcomes, stored })}`);
    }
    console.log(`joined: depth ${JSON.stringify(depth)}`);

    await hosted.mutation(flag, { run });
    const outcome = (since: number, fixture: string) =>
      device.settled
        .slice(since)
        .filter((event) => String(event.function).endsWith(`:${fixture}`))
        .map(({ outcome, code, refusal, cause }) => ({
          outcome: String(outcome),
          ...(code === undefined ? {} : { code: String(code), refusal, cause: String(cause) }),
        }));
    const deniedAt = device.settled.length;
    await device.mutation(denied, {
      id: seventh._id,
      value: new TextEncoder().encode("c".repeat(BYTES)).buffer,
    });
    await bounded(device.idle());
    const listed = await device.query(held, { id: seventh._id });
    const revId = (Array.isArray(listed) ? listed : [])
      .map((revision) => record(revision))
      .find((revision) => revision?.origin === "rejected")?.revId;
    const refusedRev = typeof revId === "string" ? revId : undefined;
    const rejoinedAt = device.settled.length;
    if (refusedRev !== undefined)
      await device.mutation(rejoined, { id: seventh._id, revId: refusedRev });
    await bounded(device.idle());
    const landed = (await hosted.query(list, { run })).find(({ n }: Nest) => n === 6)?.spent;
    const restored = {
      denied: outcome(deniedAt, "denied"),
      revId: refusedRev,
      rejoined: outcome(rejoinedAt, "rejoined"),
      bytes: landed instanceof ArrayBuffer ? landed.byteLength : undefined,
    };
    console.log(`joined: rejoined ${JSON.stringify(restored)}`);
    if (
      restored.denied[0]?.outcome !== "rejected" ||
      restored.rejoined[0]?.outcome !== "applied" ||
      restored.bytes !== BYTES
    )
      failures.push(`rejoined: ${JSON.stringify(restored)}`);

    type Listed = { n: number; revisions: unknown[] }[];
    const both = (rows: Listed) =>
      rows.length === 2 && rows.every(({ revisions }) => revisions.length === 1);
    await bounded(device.hold<Listed>(returned, { run, from: 100 }, (rows) => rows.length === 0));
    const reversedAt = device.settled.length;
    await device.mutation(reversed, { run });
    await bounded(device.idle());
    await bounded(device.hold<Listed>(returned, { run, from: 100 }, both));
    await device.online(false);
    const kept = {
      outcomes: device.settled
        .slice(reversedAt)
        .filter((event) => String(event.function).endsWith(":reversed"))
        .map(({ outcome }) => String(outcome)),
      counts: await device.query(counted, { run, from: 100 }),
    };
    console.log(`joined: reversed ${JSON.stringify(kept)}`);
    if (kept.outcomes[0] !== "applied" || JSON.stringify(kept.counts) !== "[1,1]")
      failures.push(`reversed: ${JSON.stringify(kept)}`);

    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      workload: "joined",
      ops: 10,
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: { snapshot, ordered, depth, restored, kept },
    };
    for (const failure of failures) console.error(`joined: ${failure}`);
    const path = `${out}.backend.${scale}.joined.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

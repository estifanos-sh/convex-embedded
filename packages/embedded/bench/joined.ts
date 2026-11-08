import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { GenericId, Value } from "convex/values";

import { record } from "../src/lib/record";
import { Calls } from "./linear/convex/calls";
import { Footprint } from "./linear/footprint";
import { Marks } from "./marks";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Snapshot } from "../../../docs/spec/fields/log.yaml";
import type { Serial } from "../../../docs/spec/mutations/nested.yaml";

const seed = makeFunctionReference<"mutation">("nests:seed");
const list = makeFunctionReference<"query">("nests:list");
const got = makeFunctionReference<"mutation">("joined:got");
const unread = makeFunctionReference<"mutation">("joined:unread");
const revised = makeFunctionReference<"mutation">("joined:revised");
const PUSHED = "_reference/childComponent/embedded/fields/push";

type Nest = { _id: GenericId<"nests">; n: number; body: string };

/**
 * The `joined` product check, against the private backend `run.ts --venue backend` deployed the
 * bench's application to, with one device on the addon in this process:
 *
 * 1. `got`: the documents the push of a record whose run reads a row it names by `get` before
 *    writing it had read once its `fields/push` call returned, beside `unread`'s, the same write
 *    with no read ({@link Snapshot}), reported.
 * 2. `revised`: a revision checkpoint taken while a nested call writing its row is pending is
 *    taken after that call on the deployment as on the device, so the record lands ({@link Serial}).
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
    await hosted.mutation(seed, { run, from: 0, count: 3, body: "a" });
    const rows =
      (await bounded(device.hold<Nest[]>(list, { run }, (held) => held.length === 3))) ?? [];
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
      const since = Date.now() / 1000;
      await device.mutation(reference, args);
      await bounded(device.idle());
      return await read(since, fixture);
    };

    const [first, second, third] = rows;
    if (first === undefined || second === undefined || third === undefined)
      verdict.fail(`the device holds ${rows.length} of the run's 3 rows`);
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

    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "joined",
      phase: "once",
      ops: 3,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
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
      stats: { snapshot, ordered },
    };
    for (const failure of failures) console.error(`joined: ${failure}`);
    const path = `${out}.backend.${scale}.joined.json`;
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

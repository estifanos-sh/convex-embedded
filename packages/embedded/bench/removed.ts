import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError, type GenericId, type Value } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import { canonicalJson } from "../src/lib/hash";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Faithful, Hosted, Removed } from "../../../docs/spec/fields/log.yaml";

const insert = makeFunctionReference<"mutation">("borns:insert");
const put = makeFunctionReference<"mutation">("borns:put");
const unset = makeFunctionReference<"mutation">("borns:unset");
const clear = makeFunctionReference<"mutation">("borns:clear");
const unsetRequired = makeFunctionReference<"mutation">("borns:unsetRequired");
const row = makeFunctionReference<"query">("borns:row");
const seedNotes = makeFunctionReference<"mutation">("notes:seed");

const VALUES: Record<"text" | "doc" | "count", Record<"last" | "next" | "beside", Value>> = {
  text: { last: "written", next: "written and pushed", beside: " and pushed" },
  doc: {
    last: { items: [{ n: 0 }, { n: 1 }] },
    next: { items: [{ n: 0 }, { n: 1 }, { n: 2 }] },
    beside: { items: [{ n: 0 }, { n: 1 }, { n: 2 }] },
  },
  count: { last: 5, next: 6, beside: 1 },
};

type Held = Record<string, Value> | null;

const plain = (value: unknown): string =>
  canonicalJson(
    JSON.parse(
      JSON.stringify(value ?? null, (key, held: unknown) => (key === "_id" ? undefined : held)),
    ) as Value,
  );

/**
 * The `removed` product check: the device store's own run of a removal offline ({@link Removed}),
 * a run that removes what its device's emptied, or empties what it removed ({@link Faithful}), and
 * a held text the deployment removed once it holds a device's write of it, which a device's later
 * run of its row leaves absent on every device, no row it pushes carrying a presence op, for a held
 * field's presence is its row's key. The removal waits for the deployment to hold the write: a
 * hosted run's `S` holds no device's unfolded row ({@link Hosted}), so a removal before the fold
 * leaves the device's insert beside it, as `oracle removed` holds in process.
 * It writes `PREFIX.backend.SCALE.removed.json` and exits 1 when red.
 */
export class RemovedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "removed");
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const emptied = { settled: 0, heads: 0, retained: 0 };
    const a = new Replica(join(stores, `removed-${run}-a`, "store.db"), url);
    const b = new Replica(join(stores, `removed-${run}-b`, "store.db"), url);
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the check stalled past its guard at ${stage}: ${[a, b].map((device) => JSON.stringify(device.state()).slice(0, 2000)).join(" ")}`,
        ),
      guardMs,
    );
    await a.open(true);
    await b.open(true);
    const read = (device: Replica, id: string) =>
      device.query(row, { id: id as GenericId<"borns"> }) as Promise<Held>;
    const hostedRow = (id: string) =>
      hosted.query(row, { id: id as GenericId<"borns"> }) as Promise<Held>;
    const check = (what: string, held: unknown, want: unknown): void => {
      if (plain(held) !== plain(want))
        failures.push(`${stage}: ${what} holds ${plain(held)}, not ${plain(want)}`);
    };
    const settled = async (device: Replica, what: string): Promise<void> => {
      const went = await Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
      if (!went) failures.push(`${stage}: ${what} never went idle: ${String(device.fault)}`);
    };
    const agreed = async (id: string, field: string, want: unknown): Promise<void> => {
      await settled(a, "the first device");
      await settled(b, "the second device");
      const held = (): Promise<Held[]> => Promise.all([hostedRow(id), read(a, id), read(b, id)]);
      let rows = await held();
      for (
        const deadline = performance.now() + settleMs;
        performance.now() < deadline &&
        rows.some((answer) => plain(answer?.[field]) !== plain(want));
      ) {
        await new Promise((resolve) => setTimeout(resolve, 200));
        rows = await held();
      }
      for (const [at, answer] of rows.entries())
        check(
          ["the deployment", "the first device", "the second device"][at] ?? "",
          answer?.[field],
          want,
        );
      const [deployment, first, second] = rows;
      for (const answer of [deployment, first, second])
        if (want === undefined && answer !== null && answer !== undefined && field in answer)
          failures.push(`${stage}: a row holds the key ${field}`);
    };
    try {
      for (const field of ["text", "doc", "count"] as const)
        for (const how of ["patch", "replace"] as const) {
          const { last, next, beside } = VALUES[field];
          stage = `${how} ${field}`;
          const id = (await hosted.mutation(insert, {
            run: `${run}-${how}-${field}`,
            how: "alone",
            field,
            last,
          })) as string;
          for (const device of [a, b])
            await new Promise<void>((resolve) => {
              device.watch<Held>(row, { id: id as GenericId<"borns"> }, (answer) => {
                if (answer !== null && answer !== undefined) resolve();
              });
            });
          await a.online(false);
          await a.mutation(unset, { id, field, how });
          check("the offline device", (await read(a, id))?.[field], undefined);
          await a.close();
          await a.open(false);
          check("the reopened device", (await read(a, id))?.[field], undefined);
          await a.close();
          await a.open(true);
          await new Promise<void>((resolve) => {
            a.watch<Held>(row, { id: id as GenericId<"borns"> }, (answer) => {
              if (answer !== null && answer !== undefined) resolve();
            });
          });
          await agreed(id, field, undefined);

          stage = `${how} ${field}, written again`;
          await b.mutation(put, { id, field, value: next });
          await agreed(id, field, next);

          stage = `${how} ${field}, beside an edit`;
          await a.mutation(put, { id, field, value: last });
          await agreed(id, field, last);
          await a.online(false);
          await a.mutation(unset, { id, field, how });
          await b.mutation(put, { id, field, value: next });
          await settled(b, "the second device");
          await a.online(true);
          await agreed(id, field, beside);
        }
      for (const [held, decided, want] of [
        ["empty", "remove", undefined],
        ["remove", "empty", ""],
      ] as const) {
        stage = `the device's run ${held}s, the deployment's ${decided}s`;
        const id = (await hosted.mutation(insert, {
          run: `${run}-${held}`,
          how: "alone",
          field: "text",
          last: VALUES.text.last,
        })) as string;
        await hosted.mutation(put, { id, field: "tag", value: held });
        for (const device of [a, b])
          await new Promise<void>((resolve) => {
            device.watch<Held>(row, { id: id as GenericId<"borns"> }, (answer) => {
              if (answer?.tag === held) resolve();
            });
          });
        await a.online(false);
        await a.mutation(clear, { id });
        await hosted.mutation(put, { id, field: "tag", value: decided });
        await a.online(true);
        await agreed(id, "text", want);
      }
      stage = "what the deployment removed stays absent after a device's run, no presence op sent";
      const removed = (await hosted.mutation(insert, {
        run: `${run}-removed`,
        how: "alone",
        field: "text",
        last: VALUES.text.last,
      })) as string;
      await new Promise<void>((resolve) => {
        a.watch<Held>(row, { id: removed as GenericId<"borns"> }, (answer) => {
          if (answer?.text === VALUES.text.last) resolve();
        });
      });
      await a.mutation(put, { id: removed, field: "text", value: VALUES.text.next });
      await agreed(removed, "text", VALUES.text.next);
      await hosted.mutation(unset, { id: removed, field: "text", how: "patch" });
      const removing = stage;
      for (const [name, device] of [
        ["the first device", a],
        ["the second device", b],
      ] as const)
        await new Promise<void>((resolve, reject) => {
          device.watch<Held>(
            row,
            { id: removed as GenericId<"borns"> },
            (answer) => {
              stage = `${removing}: ${name} shows text ${plain(answer?.text)}`;
              if (answer !== null && answer !== undefined && !("text" in answer)) resolve();
            },
            reject,
          );
        });
      const tampered = await a.tamper("presence");
      await a.mutation(put, { id: removed, field: "tag", value: "ran" });
      await agreed(removed, "text", undefined);
      const stripped = (await a.tamper(null)) - tampered;
      if (stripped !== 0) failures.push(`${stage}: ${stripped} rows carried a presence op`);
      stage = "a run empties a field no write stated on a row that stands";
      const unstated = (await hosted.mutation(insert, {
        run: `${run}-unstated`,
        how: "alone",
        field: "count",
        last: VALUES.count.last,
      })) as string;
      await new Promise<void>((resolve) => {
        a.watch<Held>(row, { id: unstated as GenericId<"borns"> }, (answer) => {
          if (answer?.count === VALUES.count.last) resolve();
        });
      });
      const [before, kept] = [a.settled.length, a.retained.length];
      await a.mutation(clear, { id: unstated });
      await agreed(unstated, "text", "");
      const settlements = a.settled.slice(before);
      emptied.settled = settlements.length;
      emptied.heads = settlements.filter(
        ({ revisions }) => Array.isArray(revisions) && revisions.length > 0,
      ).length;
      emptied.retained = a.retained.length - kept;
      if (emptied.settled === 0 || emptied.heads !== 0 || emptied.retained !== 0)
        failures.push(
          `${stage}: ${emptied.heads} of ${emptied.settled} settlements Head'ed, ${emptied.retained} revisions retained`,
        );
      stage = "required";
      const [note] = (await hosted.mutation(seedNotes, { run, count: 1 })) as string[];
      if (note === undefined) throw new EmbeddedError("EMBEDDED_INVARIANT", "no note");
      await new Promise<void>((resolve) => {
        a.watch<unknown>(makeFunctionReference<"query">("notes:text"), { id: note }, (answer) => {
          if (answer !== null) resolve();
        });
      });
      for (const how of ["patch", "replace"] as const)
        await a.mutation(unsetRequired, { id: note, how }).then(
          () => failures.push(`required ${how}: the device wrote it`),
          (error: unknown) => {
            const code =
              error instanceof EmbeddedError
                ? error.code
                : error instanceof ConvexError
                  ? String((error.data as { code?: string }).code)
                  : String(error);
            if (code !== "EMBEDDED_INVALID_ARGUMENT")
              failures.push(`required ${how}: refused ${code}`);
          },
        );
    } catch (error) {
      failures.push(`${stage}: ${String(error).slice(0, 400)}`);
    }
    clearTimeout(guard);
    await a.destroy();
    await b.destroy();
    const verdictRow: Row = {
      browser: "node",
      scale,
      workload: "removed",
      ops: 0,
    };
    const report = {
      browser: "node",
      rows: [verdictRow],
      timed: [
        (performance.timeOrigin + started) / 1000,
        (performance.timeOrigin + performance.now()) / 1000,
      ],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: emptied.heads, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
        emptied,
      },
    };
    console.info(`check removed: ${JSON.stringify(report.check)}`);
    for (const failure of failures) console.error(`removed: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.removed.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

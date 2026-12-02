import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import { Lineage } from "../src/component/sequenced/lineage";
import { number, record, text } from "../src/lib/record";
import type { Rendered, Unhosted } from "../../../docs/spec/fields/lineage.yaml";
import type { Deferred } from "../../../docs/spec/fields/log.yaml";
import type { Held } from "../../../docs/spec/storage/ids.md";
import type { Holds, Unlogged } from "../../../docs/spec/fields/merge.yaml";

const own = makeFunctionReference<"mutation">("kinds:own");
const staff = makeFunctionReference<"mutation">("kinds:staff");
const get = makeFunctionReference<"query">("kinds:get");
const ids = makeFunctionReference<"query">("notes:ids");
const whole = makeFunctionReference<"query">("notes:whole");
const busy = makeFunctionReference<"query">("fieldlog:busy");
const tail = makeFunctionReference<"query">("fieldlog:tail");

const head = (items: unknown): unknown => (Array.isArray(items) ? items[0] : undefined);

/** What the check reads of the run's row: its id, its age, and the ids its item and tree name. */
class Owned {
  static decode(this: void, row: unknown) {
    const held = record(row);
    const id = text(held?._id);
    const created = number(held?._creationTime);
    if (id === undefined || created === undefined) return undefined;
    const item = record(head(record(held?.nested)?.staffed));
    const owned = record(held?.page)?.owned;
    const root = record(head(owned));
    const rootId = text(root?._id);
    const child = Array.isArray(owned)
      ? owned.map(record).find((node) => rootId !== undefined && text(node?.parent) === rootId)
      : undefined;
    return {
      id,
      created,
      owner: text(item?.owner),
      editor: text(head(item?.editors)),
      root: text(root?.owner),
      child: text(child?.owner),
    };
  }
}

class Lineages {
  static decode(this: void, answer: unknown): string[] | undefined {
    const named = record(answer)?.named;
    if (!Array.isArray(named)) return undefined;
    const lineages = new Set<string>();
    for (const pair of named) {
      const lineage = text(record(pair)?.lineage);
      if (lineage === undefined) return undefined;
      lineages.add(lineage);
    }
    return [...lineages].sort();
  }
}

/**
 * The `owners` product check: {@link Rendered} for ids a device minted offline, named by an item
 * whose keys a deployment's objects hold sorted, so a component answer's ids cross in another order
 * than the component placed them. One device on the addon, holding the run's row by a watch
 * ({@link Held}), its network cut, runs `kinds:own`, two notes and a `kinds` row; once they landed
 * it runs `kinds:staff`, whose only effects are the row's nested and page documents
 * ({@link Deferred}, so a settle folds the page's log naming the notes by the ids the device
 * minted): a list item naming the first as `owner` and the second in its `editors` set, which the
 * component places owner first and the deployment's objects hold editors first, and a tree naming
 * the first at its root and the second at the root's child (a flat item whose `parent` is the
 * root's `_id`). Once the device is idle and every settle the pushes scheduled ran, the
 * deployment's row must name each note by its own hosted id at each position, and the page's log
 * must place both notes by the ids the device minted ({@link Unhosted}), the tree's child as its
 * root. The nested object, whose list items hold a value and a set, is held ({@link Holds}) and
 * has no log ({@link Unlogged}): only its row names its notes. It writes
 * `PREFIX.backend.SCALE.owners.json` and exits 1 when red.
 */
export class OwnersCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "owners");
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the owners check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `owners-${run}`, "store.db"), url);
    await device.open(true);
    const bounded = async (what: string, waited: Promise<void>) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<false>((resolve) => {
        timer = setTimeout(() => resolve(false), settleMs);
      });
      const landed = await Promise.race([waited.then(() => true as const), late]);
      clearTimeout(timer);
      if (!landed) failures.push(`${stage}: ${what} within ${settleMs} ms (${device.fault ?? ""})`);
    };
    await bounded("the device to come online", device.idle());
    const stop = device.watch(get, { run }, () => undefined);

    stage = "offline";
    device.network.cut();
    const {
      row: kinds,
      first,
      second,
    } = (await device.mutation(own, { run })) as {
      row: string;
      first: string;
      second: string;
    };
    device.network.raise();
    await bounded("the rows to land", device.idle());
    await bounded(
      "the row to read",
      device.until(get, { run }, (held) => held !== null).then(() => undefined),
    );
    await device.mutation(staff, { id: kinds, first, second });
    await bounded("the items to land", device.idle());

    stage = "settled";
    const since = Owned.decode(await hosted.query(get, { run }))?.created ?? 0;
    const live = new ConvexClient(url);
    await bounded(
      "the row's settles to run",
      new Promise<void>((resolve) => {
        const stop = live.onUpdate(
          busy,
          { since: since - 1000, paginationOpts: { numItems: 1024, cursor: null } },
          (answer) => {
            const { count, isDone } = answer as { count: number; isDone: boolean };
            if (count !== 0 || !isDone) return;
            stop();
            resolve();
          },
        );
      }),
    );
    await live.close();

    stage = "named";
    const { page: notes } = (await hosted.query(ids, {
      run,
      paginationOpts: { numItems: 8, cursor: null },
    })) as { page: string[] };
    const named = new Map(
      await Promise.all(
        notes.map(
          async (id) =>
            [((await hosted.query(whole, { id })) as { plain: string } | null)?.plain, id] as const,
        ),
      ),
    );
    const held = Owned.decode(await hosted.query(get, { run }));
    const logged = async (field: string) =>
      held === undefined
        ? undefined
        : Lineages.decode(
            await hosted.query(tail, { field: Lineage.ref("kinds", held.id, field), cursor: null }),
          );
    const found = {
      owner: held?.owner,
      editor: held?.editor,
      root: held?.root,
      child: held?.child,
      tree: await logged("page"),
    };
    const [one, two] = [named.get("first"), named.get("second")];
    const lineages = [first, second].sort();
    const wanted = {
      owner: one,
      editor: two,
      root: one,
      child: two,
      tree: lineages,
    };
    if (named.size !== 2 || JSON.stringify(found) !== JSON.stringify(wanted))
      failures.push(
        `named: the row and its logs name ${JSON.stringify(found)}, not ${JSON.stringify(wanted)}`,
      );
    stop();
    await device.destroy();
    clearTimeout(guard);

    for (const failure of failures) console.error(`owners: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "owners",
      ops: 1,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      found,
      wanted,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.owners.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}

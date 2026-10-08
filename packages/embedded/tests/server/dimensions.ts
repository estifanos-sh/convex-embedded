import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { flat, KINDS, Workload, type Kind } from "../testkit/fold";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling, type Shape, type Work } from "../testkit/scaling";

vi.setConfig({ testTimeout: 1_800_000 });

/** Groups the measured tail pushes, each its own push. */
const TAIL = 8;
/** Edits the measured tail carries. */
const EDITS = 64;

/** The widest push of `pushes` in each counter. */
function widest(pushes: readonly Cost[]): Work {
  flat(pushes);
  return {
    queries: Math.max(...pushes.map((cost) => cost.queries)),
    documentsRead: Math.max(...pushes.map((cost) => cost.documentsRead)),
    bytesRead: Math.max(...pushes.map((cost) => cost.bytesRead)),
    documentsWritten: Math.max(...pushes.map((cost) => cost.documentsWritten)),
    bytesWritten: Math.max(...pushes.map((cost) => cost.bytesWritten)),
  };
}

/**
 * A field of `kind` holding `state` entries by `writers` actors and `backlog` groups of drawn
 * edits pushed since, none imaged: the widest push of a drawn tail of `TAIL` groups after them,
 * each applied to the arena as it lands, and what reading the field's value then costs.
 */
async function pushed(
  tc: hegel.TestCase,
  kind: Kind,
  shape: { writers: number; state: number; backlog: number; edits?: number },
): Promise<{ push: Work; read: Work }> {
  const at: Address = { table: "projects", rowId: `projects:${kind}`, field: "board" };
  const host = new Host();
  const workload = new Workload(at, kind, shape.writers);
  await workload.seed(host, shape.state);
  for (let group = 0; group < shape.backlog; group += TAIL)
    await workload.tail(host, tc, EDITS, TAIL);
  const before = workload.pushes.length;
  await workload.tail(host, tc, shape.edits ?? EDITS, TAIL);
  const push = widest(workload.pushes.slice(before));
  const read = await host.measure((ctx) =>
    ctx.runQuery(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    }),
  );
  return {
    push,
    read: { readQueries: read.cost.queries, readBytes: read.cost.bytesRead },
  };
}

/** Both measures as one work, the read's counters under their own names. */
const work = ({ push, read }: { push: Work; read: Work }): Work => ({ ...push, ...read });

/**
 * A push (its admission, its fold into the arena) costs its group however many actors write the
 * field, within a logarithmic factor: the clock it reads and writes grows with the writers by a
 * log factor. Reading the field's value costs what renders, flat in its writers.
 */
test("a push and a read cost their own work however many actors write the field, as it scales", async () => {
  vi.useFakeTimers();
  const scaling = new Scaling([Scaling.flat("writers", 2, 4)], {
    slack: {
      queries: 8,
      documentsRead: 16,
      bytesRead: 32_768,
      documentsWritten: 8,
      bytesWritten: 16_384,
      readQueries: 4,
      readBytes: 8_192,
    },
  });
  await hegel.testAsync(async (tc) => {
    const kind = KINDS[tc.draw(gs.integers({ minValue: 0, maxValue: KINDS.length - 1 }))] ?? "map";
    await scaling.check(tc, async (shape: Shape) =>
      work(await pushed(tc, kind, { writers: shape["writers"] ?? 1, state: 256, backlog: 0 })),
    );
  }, settings(4));
  vi.useRealTimers();
});

/**
 * A push into a list or a tree costs its place within a logarithmic factor of what the container
 * holds: its admission's order requirements and its fold.
 */
test("a push into a list or a tree costs its place as the container scales", async () => {
  vi.useFakeTimers();
  // Each group of the measured tail edits one place, so a push reaches one container's order.
  const scaling = new Scaling([Scaling.flat("state", 1_024, 2_048)], {
    slack: {
      queries: 16,
      documentsRead: 16,
      bytesRead: 65_536,
      documentsWritten: 16,
      bytesWritten: 32_768,
    },
  });
  await hegel.testAsync(async (tc) => {
    const kind =
      (["sequence", "tree"] as const)[tc.draw(gs.integers({ minValue: 0, maxValue: 1 }))] ?? "tree";
    await scaling.check(tc, async (shape: Shape) => {
      const { push } = await pushed(tc, kind, {
        writers: 2,
        state: shape["state"] ?? 1,
        backlog: 0,
        edits: TAIL,
      });
      return push;
    });
  }, settings(4));
  vi.useRealTimers();
});

/**
 * A push costs its group however many groups the field took since its last image: nothing it
 * admits, folds or reads walks the unimaged tail.
 */
test("a push costs its group however long the unimaged tail before it, as it scales", async () => {
  vi.useFakeTimers();
  const scaling = new Scaling([Scaling.flat("backlog", 8, 24)], {
    slack: {
      queries: 8,
      documentsRead: 16,
      bytesRead: 32_768,
      documentsWritten: 8,
      bytesWritten: 16_384,
    },
  });
  await hegel.testAsync(async (tc) => {
    const kind = KINDS[tc.draw(gs.integers({ minValue: 0, maxValue: KINDS.length - 1 }))] ?? "map";
    await scaling.check(tc, async (shape: Shape) => {
      const { push } = await pushed(tc, kind, {
        writers: 2,
        state: 256,
        backlog: shape["backlog"] ?? 0,
      });
      return push;
    });
  }, settings(4));
  vi.useRealTimers();
});

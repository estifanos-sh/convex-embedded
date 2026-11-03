/**
 * The quadratics audit's gates on the TypeScript side: each runs one shape at `n` and `10n` and is
 * flat when what it counts at `10n` is at most twice what it counts at `n`. The overrides gate
 * reads the traces `crates/bench/src/merge/parity.rs scale <dir>` writes into `dir`; the hosted
 * append's (C9) are `walker/hosted.ts`'s, the planned write's (C10) `walker/planned.ts`'s. Each gate is one `gate` line, its JSON as
 * `run.ts --race scale` reads it.
 */
import { Simulation } from "./component";
import { type Cost, CompositeCost } from "./composites";
import type { HeadReads } from "./composite";
import { FilesCost } from "./files";
import { HeadCost } from "./heads";
import { type Appended, HostedCost } from "./hosted";
import { ListCost } from "./lists";
import { MarkRead } from "./markread";
import { NamesCost } from "./names";
import { OverlapCost } from "./overlaps";
import { type Largest, type Placed, PlannedCost } from "./planned";
import { QueueCost } from "./queue";
import { ReapedSweep } from "./reaped";
import { type ReleaseCount, ReleaseCost } from "./released";
import { RowsCost } from "./rows";
import { SlotsCost } from "./slots";
import { StaleWriter } from "./stale";
import { Race } from "./v2";
import { WriteCost } from "./writes";

interface Gate {
  readonly item: string;
  readonly name: string;
  readonly unit: string;
  readonly n: number;
  /** The size `large` counts at, when not `10n`. */
  readonly m?: number;
  readonly small: number;
  readonly large: number;
  /** What `large` may be, as a multiple of `small`: twice for a flat gate. */
  readonly bound?: number;
}

export class Scale {
  static async run(dir: string): Promise<{ lines: string[]; flat: boolean }> {
    const gates: Gate[] = [];
    const receipts = [await Simulation.receipts(200, 20), await Simulation.receipts(200, 200)];
    gates.push({
      item: "4",
      name: "receipts written",
      unit: "bytes a record",
      n: 20,
      small: receipts[0]?.written ?? 0,
      large: receipts[1]?.written ?? 0,
    });
    gates.push({
      item: "4",
      name: "receipts read",
      unit: "bytes a record",
      n: 20,
      small: receipts[0]?.read ?? 0,
      large: receipts[1]?.read ?? 0,
    });
    gates.push({
      item: "5",
      name: "tombstones",
      unit: "documents a batch",
      n: 500,
      small: await Simulation.tombstones(2_000),
      large: await Simulation.tombstones(20_000),
    });
    const held = [2_000, 20_000].map((events) => {
      const { records, reads } = Race.held(`${dir}/scale-${events}.json`, 5, 8);
      return Math.round(reads / Math.max(records, 1));
    });
    gates.push({
      item: "6",
      name: "overrides",
      unit: "order reads a record",
      n: 2_000,
      small: held[0] ?? 0,
      large: held[1] ?? 0,
    });
    for (const [name, unit, run] of [
      ["queue listing", "documents a listing", (count: number) => QueueCost.reads(count)],
      [
        "queue batches",
        "batches before the other field",
        (count: number) => QueueCost.batches(count),
      ],
    ] as const)
      gates.push({
        item: "C3",
        name,
        unit,
        n: 200,
        small: await run(200),
        large: await run(2_000),
      });
    gates.push({
      item: "C4",
      name: "queue names",
      unit: "documents a batch of due runs",
      n: 200,
      small: await NamesCost.reads(200),
      large: await NamesCost.reads(2_000),
    });
    const drops = [await HeadCost.drops(30), await HeadCost.drops(300)];
    for (const [name, unit, key] of [
      ["drops walk", "find steps a due tombstone", "steps"],
      ["drops reads", "documents a due tombstone", "read"],
    ] as const)
      gates.push({
        item: "C2",
        name,
        unit,
        n: 30,
        small: drops[0]?.[key] ?? 0,
        large: drops[1]?.[key] ?? 0,
      });
    const drain = [await HeadCost.drain(300), await HeadCost.drain(3_000)];
    for (const [name, unit, key] of [
      ["drain walk", "order tests a tombstone", "tests"],
      ["drain steps", "find steps a tombstone", "steps"],
      ["drain reads", "documents a tombstone", "read"],
      ["drain ranges", "index ranges a tombstone", "ranges"],
    ] as const)
      gates.push({
        item: "C2",
        name,
        unit,
        n: 300,
        small: drain[0]?.[key] ?? 0,
        large: drain[1]?.[key] ?? 0,
      });
    const standing = [await HeadCost.standing(300), await HeadCost.standing(3_000)];
    for (const [name, unit, key] of [
      ["standing ranges", "index ranges a held tombstone", "ranges"],
      ["standing reads", "documents a held tombstone", "read"],
    ] as const)
      gates.push({
        item: "C2",
        name,
        unit,
        n: 300,
        small: standing[0]?.[key] ?? 0,
        large: standing[1]?.[key] ?? 0,
      });
    const faults = [await StaleWriter.faults(100), await StaleWriter.faults(1_000)];
    for (const [name, unit, at] of [
      ["purge held", "purges taking a held run in seeded traces", 0],
      ["purge left", "due dropped runs left once the floor passes in seeded traces", 1],
      ["stale parted", "devices parted, or snapshotting with their pin held, in seeded traces", 2],
    ] as const)
      gates.push({
        item: "C2",
        name,
        unit,
        n: 100,
        small: faults[0]?.[at] ?? 0,
        large: faults[1]?.[at] ?? 0,
        bound: 0,
      });
    const reaped = await Promise.all(
      [20, 200].map(async (count) => [
        await ReapedSweep.run(count, true),
        await ReapedSweep.run(count, false),
      ]),
    );
    for (const [name, unit, key] of [
      ["reaped left", "documents a detached field holds once its owed sweep ran", "left"],
      ["reaped failed", "sweep jobs failing on a detached field", "failed"],
    ] as const)
      gates.push({
        item: "reap",
        name,
        unit,
        n: 20,
        small: (reaped[0] ?? []).reduce((sum, each) => sum + each[key], 0),
        large: (reaped[1] ?? []).reduce((sum, each) => sum + each[key], 0),
        bound: 0,
      });
    const [releaseFew, releaseMany] = [await ReleaseCost.run(200), await ReleaseCost.run(2_000)];
    for (const [name, unit, count, bound] of [
      [
        "release reads again",
        "record rows a release slice reads that a slice before it read",
        (cost: ReleaseCount) => cost.again,
        0,
      ],
      [
        "release left",
        "record and replaced rows a release job leaves",
        (cost: ReleaseCount) => cost.left,
        0,
      ],
      [
        "release slices",
        "slices per 100 rows released",
        (cost: ReleaseCount) => Math.round((cost.slices * 100) / (cost.read + 1)),
        2,
      ],
    ] as const)
      gates.push({
        item: "release",
        name,
        unit,
        n: 200,
        small: count(releaseFew),
        large: count(releaseMany),
        bound,
      });
    gates.push({
      item: "C2",
      name: "placing tracks",
      unit: "tracks rows read a placed record",
      n: 200,
      small: (await HeadCost.tracks(200)).read,
      large: (await HeadCost.tracks(2_000)).read,
    });
    gates.push({
      item: "C2",
      name: "resumed walk",
      unit: "documents a drain of 30 due tombstones",
      n: 300,
      small: await HeadCost.resume(300, 30),
      large: await HeadCost.resume(3_000, 30),
    });
    gates.push({
      item: "C8",
      name: "searched render",
      unit: "renders from the start a batch",
      n: 800,
      small: await HeadCost.render(800),
      large: await HeadCost.render(8_000),
    });
    const [marksSmall, marksLarge] = [await MarkRead.reads(100), await MarkRead.reads(1_000)];
    for (const [name, unit, count] of [
      ["marks read", "order lookups a mark of B", (cost: typeof marksSmall) => cost.read],
      ["marks compile", "order lookups a mark of B", (cost: typeof marksSmall) => cost.compile],
    ] as const)
      gates.push({
        item: "C8",
        name,
        unit,
        n: 100,
        small: Math.round(count(marksSmall) / 100),
        large: Math.round(count(marksLarge) / 1_000),
      });
    const [filesSmall, filesLarge] = [await FilesCost.run(200), await FilesCost.run(2_000)];
    for (const [name, unit, count] of [
      ["page file urls", "getUrl calls an answer", (cost: typeof filesSmall) => cost.urls],
      ["page file bytes", "bytes an answer", (cost: typeof filesSmall) => cost.bytes],
    ] as const)
      gates.push({
        item: "C6",
        name,
        unit,
        n: 200,
        small: count(filesSmall),
        large: count(filesLarge),
      });
    const [rowsSmall, rowsLarge] = [await RowsCost.run(200), await RowsCost.run(2_000)];
    gates.push({
      item: "C5",
      name: "row gets",
      unit: "render calls past one a batch",
      n: 200,
      small: rowsSmall,
      large: rowsLarge,
    });
    gates.push({
      item: "20",
      name: "clones",
      unit: "elements stepped",
      n: 100_000,
      small: SlotsCost.run(100_000),
      large: SlotsCost.run(1_000_000),
    });
    gates.push(
      {
        item: "Q6",
        name: "sweeps",
        unit: "order reads and elements stepped",
        n: 600,
        small: ListCost.sweeps(600),
        large: ListCost.sweeps(6_000),
      },
      {
        item: "Q8",
        name: "members",
        unit: "values decoded",
        n: 500,
        small: ListCost.members(500),
        large: ListCost.members(5_000),
      },
      {
        item: "Q15",
        name: "tree clones",
        unit: "elements stepped",
        n: 600,
        small: ListCost.trees(600),
        large: ListCost.trees(6_000),
      },
      {
        item: "Q16",
        name: "containers",
        unit: "sibling slots read a page asked for",
        n: 600,
        small: ListCost.containers(600),
        large: ListCost.containers(6_000),
      },
      {
        item: "Q17",
        name: "plain appends",
        unit: "keys spelled",
        n: 800,
        small: ListCost.appends(800),
        large: ListCost.appends(8_000),
      },
      {
        item: "Q3",
        name: "text compile",
        unit: "code units read per 100 scalars",
        n: 20_000,
        small: WriteCost.compile(20_000),
        large: WriteCost.compile(200_000),
      },
      {
        item: "Q3",
        name: "text write",
        unit: "code units read per 100 scalars",
        n: 20_000,
        small: WriteCost.device(20_000),
        large: WriteCost.device(200_000),
      },
      {
        item: "Q7",
        name: "assigns",
        unit: "key comparisons past the bounds check's",
        n: 100,
        small: WriteCost.assigns(100),
        large: WriteCost.assigns(1_000),
      },
      {
        item: "Q9",
        name: "settle",
        unit: "order reads and elements stepped",
        n: 200,
        small: ListCost.settle(200),
        large: ListCost.settle(2_000),
        bound: 20,
      },
    );
    for (const [name, run] of [
      ["overlaps", OverlapCost.assign],
      ["reopened", OverlapCost.reopened],
    ] as const)
      gates.push({
        item: name === "overlaps" ? "M1" : "M2",
        name,
        unit: "elements, descents and index steps",
        n: 50,
        small: run(50),
        large: run(500),
        bound: 20,
      });
    const [few, many] = [await CompositeCost.run(200, true), await CompositeCost.run(2_000, true)];
    for (const [name, unit, count] of [
      ["composite batch renders", "JSON units a batch", (cost: Cost) => cost.rendered],
      ["composite batch reads", "documents a batch", (cost: Cost) => cost.batch],
      ["composite batch decodes", "pages decoded a batch", (cost: Cost) => cost.decoded],
      ["composite B order pages", "order pages a B", (cost: Cost) => cost.orders],
      ["composite compile reads", "documents a compile", (cost: Cost) => cost.compile],
    ] as const)
      gates.push({
        item: "C1",
        name,
        unit,
        n: 200,
        small: count(few),
        large: count(many),
      });
    gates.push({
      item: "C1",
      name: "composite read-ahead link bytes",
      unit: "bytes a linked record answers",
      n: 200,
      small: await CompositeCost.chain(200),
      large: await CompositeCost.chain(2_000),
    });
    gates.push({
      item: "C1",
      name: "composite read-ahead rebuilt B mismatches",
      unit: "records a link rebuilds into another B than the record read whole",
      n: 4,
      small: await CompositeCost.linked(4),
      large: await CompositeCost.linked(16),
      bound: 0,
    });
    gates.push({
      item: "C1",
      name: "composite read-ahead hosted keyed mismatches",
      unit: "records a link with hosted ids rebuilds into another B than the record read whole",
      n: 4,
      small: await CompositeCost.keyed(4),
      large: await CompositeCost.keyed(16),
      bound: 0,
    });
    const [handedFew, handedMany] = [
      await CompositeCost.handed(200),
      await CompositeCost.handed(2_000),
    ];
    gates.push(
      {
        item: "C1",
        name: "composite read-ahead ids hosted",
        unit: "ids a linked record's push hosts for its run",
        n: 200,
        small: handedFew.hosted,
        large: handedMany.hosted,
      },
      {
        item: "C1",
        name: "composite run row bytes",
        unit: "bytes a linked record's read-ahead row hands its run past B's JSON and frame",
        n: 200,
        small: handedFew.bytes,
        large: handedMany.bytes,
      },
      {
        item: "C1",
        name: "composite run B frame",
        unit: "bytes of B's frame a linked record's run takes: its folds' changed pages, whole",
        n: 200,
        small: handedFew.frame,
        large: handedMany.frame,
        bound: 3,
      },
      {
        item: "C1",
        name: "composite run B JSON",
        unit: "UTF-16 units of B's JSON a record's run reads, as plain Convex reads the document",
        n: 200,
        small: handedFew.json,
        large: handedMany.json,
        bound: 11,
      },
    );
    gates.push({
      item: "C1",
      name: "composite write crossed bytes",
      unit: "bytes a record's push hands its compile",
      n: 200,
      small: await CompositeCost.crossed(200),
      large: await CompositeCost.crossed(2_000),
    });
    gates.push({
      item: "C1",
      name: "composite enqueued bytes",
      unit: "bytes a linked record's run hands enqueue on a fold cursor: sealed B and its write's cut",
      n: 200,
      small: await CompositeCost.enqueued(200),
      large: await CompositeCost.enqueued(2_000),
    });
    gates.push({
      item: "C1",
      name: "composite windowed compile mismatches",
      unit: "records whose windowed compile differs from the whole law's",
      n: 4,
      small: await CompositeCost.windowed(4),
      large: await CompositeCost.windowed(16),
      bound: 0,
    });
    gates.push({
      item: "C1",
      name: "composite windowed edge cases that differ",
      unit: "writes at a window's edges whose windowed compile differs from the whole law's",
      n: 6,
      small: await CompositeCost.edges(6),
      large: await CompositeCost.edges(40),
      bound: 0,
    });
    gates.push({
      item: "C1",
      name: "composite windowed law runs",
      unit: "runs of the write law a compile of a list beside a set makes",
      n: 2_000,
      small: await CompositeCost.laws(2_000),
      large: await CompositeCost.laws(8_000),
    });
    gates.push({
      item: "C1",
      name: "composite nested list law runs",
      unit: "runs of the write law a windowed compile of an append to an item's plain list makes",
      n: 2_000,
      m: 8_000,
      small: await CompositeCost.nested(2_000),
      large: await CompositeCost.nested(8_000),
    });
    const [compiledFew, compiledMany, compiledCap] = [
      await CompositeCost.compiled(200),
      await CompositeCost.compiled(2_000),
      await CompositeCost.compiled(8_128),
    ].map((pages) => Math.round(pages * 100) / 100);
    gates.push(
      {
        item: "C1",
        name: "composite compile page reads",
        unit: "pages a compile of a plain list's append reads of its B, per record",
        n: 200,
        small: compiledFew ?? 0,
        large: compiledMany ?? 0,
      },
      {
        item: "C1",
        name: "composite compile page reads at the cap",
        unit: "pages a compile of a plain list's append reads of its B, per record",
        n: 2_000,
        m: 8_128,
        small: compiledMany ?? 0,
        large: compiledCap ?? 0,
      },
    );
    const [hostedFew, hostedMany] = [await HostedCost.append(800), await HostedCost.append(8_000)];
    for (const [name, unit, count] of [
      [
        "hosted append restores",
        "item containers restored per 1000 items of the list",
        (cost: Appended, n: number) => Math.round((cost.restores * 1_000) / n),
      ],
      ["hosted append hashes", "digests taken", (cost: Appended) => cost.hashes],
      [
        "hosted append write restores",
        "item containers the write restored",
        (cost: Appended) => cost.written.restores,
      ],
      [
        "hosted append write documents",
        "documents the write read",
        (cost: Appended) => cost.written.documents,
      ],
      [
        "hosted append write hashes",
        "digests the write took",
        (cost: Appended) => cost.written.hashes,
      ],
      [
        "hosted append bytes",
        "bytes allocated per item of the list",
        (cost: Appended) => cost.bytes,
      ],
      [
        "hosted append documents",
        "documents read per 1000 items of the list",
        (cost: Appended, n: number) => Math.round((cost.documents * 1_000) / n),
      ],
      [
        "hosted append read",
        "bytes read per item of the list",
        (cost: Appended, n: number) => Math.round(cost.read / n),
      ],
    ] as const)
      gates.push({
        item: "C9",
        name,
        unit,
        n: 800,
        small: count(hostedFew, 800),
        large: count(hostedMany, 8_000),
      });
    const [plannedFew, plannedMany] = [
      await PlannedCost.place(800),
      await PlannedCost.place(8_000),
    ];
    for (const [name, unit, count] of [
      ["planned write hashes", "digests a document written", (cost: Placed) => cost.hashes],
      ["planned write bytes", "bytes allocated a document written", (cost: Placed) => cost.bytes],
      ["planned write runs", "runs of work on the field", (cost: Placed) => cost.runs],
      [
        "planned write documents",
        "documents read per 100 documents written",
        (cost: Placed) => Math.round((cost.documents * 100) / Math.max(cost.written, 1)),
      ],
      [
        "planned write read",
        "bytes read a document written",
        (cost: Placed) => Math.round(cost.read / Math.max(cost.written, 1)),
      ],
    ] as const)
      gates.push({
        item: "C10",
        name,
        unit,
        n: 800,
        small: count(plannedFew),
        large: count(plannedMany),
      });
    const [largestFew, largestMany] = [
      await PlannedCost.largest(1_000),
      await PlannedCost.largest(10_000),
    ];
    for (const [name, unit, count] of [
      [
        "largest planned write hashes",
        "digests per node the costliest write places",
        (cost: Largest) => Math.round(cost.hashes / Math.max(cost.nodes, 1)),
      ],
      ["largest planned write runs", "runs of work on the field", (cost: Largest) => cost.runs],
    ] as const)
      gates.push({
        item: "C10",
        name,
        unit,
        n: 1_000,
        small: count(largestFew),
        large: count(largestMany),
      });
    gates.push({
      item: "C10",
      name: "planned dense write refused",
      unit: "plans a write of which the log page refuses",
      n: 40,
      small: await PlannedCost.refused(40),
      large: await PlannedCost.refused(100),
      bound: 0,
    });
    const [headFew, headMany] = [await CompositeCost.head(200), await CompositeCost.head(2_000)];
    const [textFew, textMany] = [await MarkRead.head(100), await MarkRead.head(1_000)];
    gates.push(
      {
        item: "C1",
        name: "head compile pages (list)",
        unit: "order and view pages a Head's compile reads per 1000 items",
        n: 200,
        small: Math.round((headFew.pages.of * 1_000) / 200),
        large: Math.round((headMany.pages.of * 1_000) / 2_000),
      },
      {
        item: "C8",
        name: "head compile pages (rich text)",
        unit: "order and view pages a Head's compile reads per 100 marks",
        n: 100,
        small: Math.round((textFew.pages.of * 100) / 100),
        large: Math.round((textMany.pages.of * 100) / 1_000),
      },
    );
    for (const [name, unit, count, bound] of [
      [
        "head compile pages past one compile",
        "order and view pages a Head's compile reads beyond the first compile's",
        (cost: HeadReads) => cost.pages.of - cost.pages.once,
        0,
      ],
      [
        "head compile documents past one compile",
        "documents a Head's compile reads beyond the first compile's",
        (cost: HeadReads) => cost.documents.of - cost.documents.once,
        0,
      ],
      [
        "head compile output mismatches",
        "outputs differing from two separate compiles",
        (cost: HeadReads) => cost.mismatches,
        0,
      ],
    ] as const)
      gates.push(
        {
          item: "C1",
          name: `${name} (list)`,
          unit,
          n: 200,
          small: count(headFew),
          large: count(headMany),
          bound,
        },
        {
          item: "C8",
          name: `${name} (rich text)`,
          unit,
          n: 100,
          small: count(textFew),
          large: count(textMany),
          bound,
        },
      );
    const pass = ({ small, large, bound = 2 }: Gate): boolean =>
      large <= bound * Math.max(small, 1);
    const lines = gates.map(
      (gate) =>
        `gate ${JSON.stringify({ item: gate.item, gate: `${gate.name} (TS)`, unit: gate.unit, n: gate.n, m: gate.m ?? 10 * gate.n, at: gate.small, atM: gate.large, bound: `<= ${gate.bound ?? 2}x`, pass: pass(gate) })}`,
    );
    return { lines, flat: gates.every(pass) };
  }
}

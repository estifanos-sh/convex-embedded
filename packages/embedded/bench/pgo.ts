import { join } from "node:path";

import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";

const seed = makeFunctionReference<"mutation">("cards:seed");
const one = makeFunctionReference<"query">("cards:one");
const cards = makeFunctionReference<"query">("cards:page");
const create = makeFunctionReference<"mutation">("notes:create");
const retitle = makeFunctionReference<"mutation">("notes:retitle");
const whole = makeFunctionReference<"query">("notes:whole");
const paper = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const type = makeFunctionReference<"mutation">("papers:type");
const trim = makeFunctionReference<"mutation">("papers:trim");
const outline = makeFunctionReference<"query">("papers:outline");
const blocks = makeFunctionReference<"query">("papers:page");

/** What a run sizes: the training's, and a second that shares no length or text with it. */
interface Shape {
  readonly rows: number;
  readonly watches: number;
  readonly keystrokes: number;
  readonly blocks: number;
  readonly land: number;
  readonly sentence: string;
}

const TRAINED: Shape = {
  rows: 1_000,
  watches: 50,
  keystrokes: 400,
  blocks: 300,
  land: 20,
  sentence: "the quick brown fox jumps over the lazy dog while the editor keeps typing ",
};

const UNSEEN: Shape = {
  rows: 700,
  watches: 35,
  keystrokes: 550,
  blocks: 210,
  land: 25,
  sentence: "pack my box with five dozen liquor jugs, then sort every note by its title ",
};

/**
 * The workloads `tools/build.ts` trains the shipped core on, one offline device on the instrumented
 * addon: the install and one row at a time (`floor`), keystrokes into a note whose every page is
 * watched (`typing`), and a paper's blocks grown and typed into under a paginated watch (`growth`).
 * Nothing here is measured; the run's only product is the profile the addon writes as the process ends.
 */
export class Training {
  private readonly device: Replica;

  constructor(
    directory: string,
    private readonly shape: Shape,
  ) {
    this.device = new Replica(join(directory, "training.db"), "http://127.0.0.1:9");
  }

  async run(): Promise<void> {
    await this.device.open(false);
    try {
      await this.floor();
      await this.typing();
      await this.growth();
    } finally {
      await this.device.close();
    }
  }

  private async floor(): Promise<void> {
    for (let n = 0; n < this.shape.rows; n += 1) await this.device.mutation(seed, { n });
    const stops: Array<() => void> = [];
    for (let n = 0; n < this.shape.watches; n += 1)
      stops.push(
        this.device.watch(one, { n: n * (this.shape.rows / this.shape.watches) }, () => {}),
      );
    await this.device.query(cards, { limit: 100 });
    for (const stop of stops) stop();
  }

  private async typing(): Promise<void> {
    const id = String(await this.device.mutation(create, {}));
    const stop = this.device.watch(whole, { id }, () => {});
    const pages: Array<() => void> = [];
    for (let limit = 10; limit <= 100; limit += 10)
      pages.push(this.device.watch(cards, { limit }, () => {}));
    let title = "";
    for (let key = 0; key < this.shape.keystrokes; key += 1) {
      title += this.shape.sentence[key % this.shape.sentence.length] ?? " ";
      await this.device.mutation(retitle, { id, title });
      if (key % this.shape.land === this.shape.land - 1)
        await this.device.query(cards, { limit: 10 + key });
    }
    for (const done of pages) done();
    stop();
  }

  private async growth(): Promise<void> {
    const id = String(await this.device.mutation(paper, { run: "training" }));
    const ids: string[] = [];
    const order = this.device.watch(outline, { paper: id }, () => {});
    const page = this.device.watch(
      blocks,
      { paper: id, paginationOpts: { numItems: 25, cursor: null } },
      () => {},
    );
    for (let at = 0; at < this.shape.blocks; at += 1) {
      let base = this.shape.sentence.slice(0, 1 + (at % this.shape.sentence.length));
      const block = String(
        await this.device.mutation(insert, {
          paper: id,
          after: at % 3 === 0 || ids.length === 0 ? null : (ids[ids.length - 1] ?? null),
          text: base,
        }),
      );
      ids.push(block);
      for (let key = 0; key < 4; key += 1) {
        const text = base + (this.shape.sentence[(at + key) % this.shape.sentence.length] ?? " ");
        await this.device.mutation(type, { id: block, text, base });
        base = text;
      }
    }
    for (let at = 0; at < this.shape.blocks / 3; at += 1)
      await this.device.mutation(trim, { paper: id });
    order();
    page();
  }
}

const [directory, which] = process.argv.slice(2);
if (directory === undefined) throw new Error("usage: pgo.mjs <store directory> [unseen]");
await new Training(directory, which === "unseen" ? UNSEEN : TRAINED).run();

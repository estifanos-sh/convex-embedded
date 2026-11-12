import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

const seed = makeFunctionReference<"mutation">("controls:seed");
const revise = makeFunctionReference<"mutation">("controls:revise");
const point = makeFunctionReference<"query">("controls:point");

const MARKS = 0x4e00;

interface Quantiles {
  readonly p50: number | undefined;
  readonly p99: number | undefined;
  readonly count: number;
}

/** The `found` check's control: Convex's own clients typing into a plain row found by its index. */
export class FoundControl {
  constructor(
    private readonly url: string,
    private readonly typists: number,
    private readonly clients: number,
    private readonly operations: number,
    private readonly scale: number,
  ) {}

  async run(): Promise<{ visible: Quantiles; returned: Quantiles; failed: number }> {
    const run = crypto.randomUUID().slice(0, 8);
    await new ConvexHttpClient(this.url).mutation(seed, { run, count: 1, bytes: this.scale });
    const total = this.typists * this.operations;
    const born = new Map<number, number>();
    const visible: number[] = [];
    const returned: number[] = [];
    let failed = 0;
    const clients = Array.from({ length: this.clients }, () => new ConvexClient(this.url));
    const shown = await Promise.all(
      clients.map(
        (client, index) =>
          new Promise<{ all: Promise<void> }>((ready) => {
            const seen = new Set<number>();
            let done = () => {};
            const all = new Promise<void>((resolve) => {
              done = resolve;
            });
            client.onUpdate(point, { run, nonce: 0 }, (row: { body: string } | null) => {
              if (row === null) return;
              const at = performance.now();
              for (const ch of row.body) {
                const mark = (ch.codePointAt(0) ?? 0) - MARKS;
                if (mark < 0 || mark >= total || seen.has(mark)) continue;
                seen.add(mark);
                const from = born.get(mark);
                if (from !== undefined && Math.floor(mark / this.operations) !== index)
                  visible.push(at - from);
              }
              ready({ all });
              if (seen.size + failed >= total) done();
            });
          }),
      ),
    );
    await Promise.all(
      clients.slice(0, this.typists).map(async (client, index) => {
        let random = 7 + index * 7919;
        const pick = (bound: number) => {
          random = (random * 1103515245 + 12345) % 2147483648;
          return random % (bound + 1);
        };
        const rate = 5 + pick(300) / 100;
        let due = performance.now();
        const typed: Promise<void>[] = [];
        for (let at = 0; at < this.operations; at += 1) {
          due += (-Math.log(1 - pick(999_999) / 1_000_000) * 1000) / rate;
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - performance.now())));
          const mark = index * this.operations + at;
          const arrived = performance.now();
          born.set(mark, arrived);
          typed.push(
            client
              .mutation(revise, {
                run,
                pos: pick(this.scale + at),
                text: String.fromCodePoint(MARKS + mark),
              })
              .then(
                () => void returned.push(performance.now() - arrived),
                () => void (failed += 1),
              ),
          );
        }
        await Promise.all(typed);
      }),
    );
    if (failed === 0) await Promise.all(shown.map(({ all }) => all));
    await Promise.all(clients.map((client) => client.close()));
    return {
      visible: FoundControl.#quantiles(visible),
      returned: FoundControl.#quantiles(returned),
      failed,
    };
  }

  static #quantiles(this: void, values: readonly number[]): Quantiles {
    const sorted = [...values].sort((a, b) => a - b);
    const at = (q: number) => sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))];
    return { p50: at(0.5), p99: at(0.99), count: sorted.length };
  }
}

import type {
  FunctionReference,
  GenericDataModel,
  GenericQueryCtx,
  TransactionLimits,
  TransactionMetrics,
} from "convex/server";

import { Carried } from "../lib/carried";
import { inadmissible } from "../lib/error";
import { Limit } from "../lib/limit";
import { Rows } from "../lib/rows";
import type { Loaded } from "../component/loaded";
import { Transport } from "./transport";
import type { Nested } from "../../../../docs/spec/runtime/meta.yaml";

type Metered = { readonly meta: { getTransactionMetrics(): Promise<TransactionMetrics> } };

/** {@link Nested} */
export interface Pointed {
  readonly table: string | undefined;
  readonly id: string;
  read(): Promise<unknown>;
}

/** {@link Nested} */
export interface Looked {
  readonly most: number;
  readonly loads?: string;
  readonly job?: string;
  read(): Promise<unknown>;
}

/** {@link Nested} */
export class Tally {
  static readonly #JOBS = "_scheduled_functions";
  static readonly #carried = new Carried("embeddedTally", Tally);

  /** {@link Nested} */
  readonly #named = new Rows<true>();
  readonly #loaded = new Set<string>();
  #asked = 0;
  #apart = 0;

  constructor(
    private readonly ctx: Metered,
    private readonly from: number,
    private readonly handed: number,
  ) {}

  static async open(
    this: void,
    ctx: Metered,
    budget: TransactionLimits | undefined,
  ): Promise<Tally | undefined> {
    const handed = budget?.databaseQueries;
    if (handed === undefined) return undefined;
    const { databaseQueries } = await ctx.meta.getTransactionMetrics();
    return new Tally(ctx, databaseQueries.used, handed);
  }

  static decode(this: void, ctx: object): Tally | undefined {
    return Tally.#carried.decode(ctx);
  }

  on<Ctx extends object>(ctx: Ctx): Ctx {
    return Tally.#carried.on(ctx, this);
  }

  get asked(): number {
    return this.#asked;
  }

  /** {@link Nested} */
  static within(
    this: void,
    tally: Tally | undefined,
    named: TransactionLimits | undefined,
    stale: boolean,
  ): TransactionLimits | undefined {
    if (tally === undefined || stale) return named;
    const left = tally.#left;
    return { ...named, databaseQueries: Math.min(named?.databaseQueries ?? left, left) };
  }

  /** {@link Nested} */
  static convex(this: void, limits: TransactionLimits | undefined): TransactionLimits {
    const { databaseQueries: _asked, ...held } = limits ?? {};
    return held;
  }

  async act<T>(work: () => Promise<T>): Promise<T> {
    const before = await this.#read();
    const apart = this.#apart;
    try {
      return await work();
    } finally {
      this.#asked += (await this.#read()) - before - (this.#apart - apart);
      this.#hold();
    }
  }

  /** {@link Nested} */
  async effect<T>(work: () => Promise<T>, look: Looked): Promise<T> {
    this.#hold();
    const { most, loads, job } = look;
    if (this.#left < most && (loads === undefined || !this.#loaded.has(loads)))
      await this.act(async () => {
        const before = await this.#read();
        const found = await look.read();
        if (loads !== undefined) this.#loaded.add(loads);
        if (job === undefined || found === null || (await this.#read()) === before) return;
        this.#apart += 1;
        this.#named.set(Tally.#JOBS, job, true);
      });
    const answered = await this.act(work);
    if (loads !== undefined) this.#loaded.add(loads);
    return answered;
  }

  /** {@link Nested} */
  get(id: unknown): void {
    if (typeof id === "string") this.asks(Tally.#JOBS, id);
  }

  /** {@link Nested} */
  async write<T>(work: () => Promise<T>, row?: Pointed): Promise<T> {
    if (row === undefined) return await work();
    if (this.#left === 0)
      await this.act(async () => {
        this.asks(row.table, row.id);
        await row.read().catch(() => undefined);
      });
    return await this.act(async () => {
      this.asks(row.table, row.id);
      return await work();
    });
  }

  /** {@link Nested} */
  asks(table: string | undefined, id: string): void {
    if (table === undefined || !this.#named.has(table, id)) return;
    this.#named.delete(table, id);
    this.#asked += 1;
  }

  async name<T>(table: string, id: string, read: () => Promise<T>): Promise<T> {
    const before = this.#apart;
    try {
      return await this.apart(read);
    } finally {
      if (this.#apart > before) this.#named.set(table, id, true);
    }
  }

  async apart<T>(read: () => Promise<T>): Promise<T> {
    const before = await this.#read();
    try {
      return await read();
    } finally {
      this.#apart += (await this.#read()) - before;
    }
  }

  beside<Ctx extends Pick<GenericQueryCtx<GenericDataModel>, "runQuery">>(ctx: Ctx): Ctx {
    const runQuery: Ctx["runQuery"] = (query, ...args) =>
      this.apart(() => ctx.runQuery(query, ...args));
    return { ...ctx, runQuery };
  }

  /** {@link Nested} */
  async load(loaded: Loaded | undefined, called: string): Promise<void> {
    if ((await Tally.loads(loaded, called)) === true) this.#asked += 1;
    this.#hold();
  }

  static async loads(
    this: void,
    loaded: Loaded | undefined,
    called: string,
  ): Promise<boolean | undefined> {
    const { module } = new Transport(called);
    const reference: FunctionReference<"query"> = new Transport(called).reference<"query">();
    return await loaded?.reads(module, reference);
  }

  add(asked: number | undefined): void {
    this.#asked += asked ?? 0;
  }

  shown(metrics: TransactionMetrics): TransactionMetrics {
    const { used, remaining } = metrics.databaseQueries;
    return {
      ...metrics,
      databaseQueries: { used, remaining: Math.min(remaining, this.#left) },
    };
  }

  get #limit(): number {
    return this.from + this.handed;
  }

  get #left(): number {
    return Math.max(0, this.handed - this.#asked);
  }

  async #read(): Promise<number> {
    return (await this.ctx.meta.getTransactionMetrics()).databaseQueries.used;
  }

  #hold(): void {
    if (this.#asked > this.handed)
      throw inadmissible("limitExceeded", Limit.text("databaseQueries", this.#limit));
  }
}

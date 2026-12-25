import {
  type PaginationResult,
  paginationOptsValidator,
  paginationResultValidator,
} from "convex/server";
import { type Infer, v } from "convex/values";

import { internal } from "./_generated/api";
import { internalAction, internalMutation, internalQuery } from "./_generated/server";
import { execution, spanAttribute, spanEvent } from "./schema";

type SpanValue = string | number | boolean | string[];
type Attribute = { key: string; value: SpanValue };
type Event = { name: string; offset: number; attributes: Attribute[] };
type Span = {
  name: string;
  start: number;
  end: number;
  error?: string;
  attributes: Attribute[];
  events: Event[];
};
type Batch = { platform: string; device: string; build: string; deployment: string; spans: Span[] };

const object = (input: unknown): Record<string, unknown> | undefined =>
  typeof input === "object" && input !== null && !Array.isArray(input)
    ? Object.fromEntries(Object.entries(input))
    : undefined;

function decodeValue(input: unknown): SpanValue | undefined {
  if (typeof input === "string" || typeof input === "number" || typeof input === "boolean")
    return input;
  if (Array.isArray(input) && input.every((each) => typeof each === "string")) return input;
  return undefined;
}

function decodeAttributes(input: unknown): Attribute[] | undefined {
  if (!Array.isArray(input)) return undefined;
  const decoded: Attribute[] = [];
  for (const attribute of input) {
    const pair = object(attribute);
    const value = decodeValue(pair?.value);
    if (typeof pair?.key !== "string" || value === undefined) return undefined;
    decoded.push({ key: pair.key, value });
  }
  return decoded;
}

function decodeEvent(input: unknown): Event | undefined {
  const fields = object(input);
  const attributes = decodeAttributes(fields?.attributes);
  if (typeof fields?.name !== "string" || typeof fields.offset !== "number") return undefined;
  if (attributes === undefined) return undefined;
  return { name: fields.name, offset: fields.offset, attributes };
}

/** The client spans' attributes that hold what a log stream names otherwise, under its names. */
const CONVEX = new Map([
  ["function", "function.path"],
  ["read", "usage.database_read_documents"],
  ["written", "usage.database_write_documents"],
]);

function decodeSpan(input: unknown): Span | undefined {
  const fields = object(input);
  if (fields === undefined) return undefined;
  const { name, start, end, error } = fields;
  if (typeof name !== "string" || typeof start !== "number" || typeof end !== "number")
    return undefined;
  if (error !== undefined && typeof error !== "string") return undefined;
  const attributes = decodeAttributes(fields.attributes);
  if (attributes === undefined || !Array.isArray(fields.events)) return undefined;
  const events: Event[] = [];
  for (const event of fields.events) {
    const decoded = decodeEvent(event);
    if (decoded === undefined) return undefined;
    events.push(decoded);
  }
  return {
    name,
    start,
    end,
    ...(error === undefined ? {} : { error }),
    attributes: attributes.map(({ key, value }) => ({ key: CONVEX.get(key) ?? key, value })),
    events,
  };
}

/** An exporter's POST body, or `undefined` for anything else. */
export function decodeBatch(input: unknown): Batch | undefined {
  const fields = object(input);
  if (fields === undefined) return undefined;
  const { platform, device, build, deployment, spans } = fields;
  if (
    typeof platform !== "string" ||
    typeof device !== "string" ||
    typeof build !== "string" ||
    typeof deployment !== "string" ||
    !Array.isArray(spans)
  )
    return undefined;
  const decoded: Span[] = [];
  for (const span of spans) {
    const each = decodeSpan(span);
    if (each === undefined) return undefined;
    decoded.push(each);
  }
  return { platform, device, build, deployment, spans: decoded };
}

const span = v.object({
  name: v.string(),
  start: v.number(),
  end: v.number(),
  error: v.optional(v.string()),
  attributes: v.array(spanAttribute),
  events: v.array(spanEvent),
});

const batch = {
  platform: v.string(),
  device: v.string(),
  build: v.string(),
  deployment: v.string(),
  spans: v.array(span),
};

/** One batch of finished spans an exporter posted. */
export const record = internalMutation({
  args: batch,
  returns: v.null(),
  handler: async (ctx, { spans, ...origin }) => {
    for (const { end, ...span } of spans) {
      await ctx.db.insert("telemetry", { ...origin, ...span, duration: end - span.start });
    }
    return null;
  },
});

/** A span as {@link spans} returns it. */
type Spanned = {
  name: string;
  platform: string;
  duration: number;
  events: { name: string; offset: number }[];
};

/** A window of time: from `since`, up to `until` when given. */
const within = { since: v.number(), until: v.optional(v.number()) };

/**
 * The spans that started in the window, a page at a time: each one's duration and its events'
 * offsets from its start, in milliseconds, raw so a caller merges pages into one window's
 * percentiles ({@link summary}).
 */
export const spans = internalQuery({
  args: { ...within, paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
    v.object({
      name: v.string(),
      platform: v.string(),
      duration: v.number(),
      events: v.array(v.object({ name: v.string(), offset: v.number() })),
    }),
  ),
  handler: async (ctx, { since, until, paginationOpts }) => {
    const read = await ctx.db
      .query("telemetry")
      .withIndex("by_start", (q) => q.gte("start", since).lt("start", until ?? Infinity))
      .paginate(paginationOpts);
    const page = read.page.map(({ name, platform, duration, events }) => ({
      name,
      platform,
      duration,
      events: events.map((event) => ({ name: event.name, offset: event.offset })),
    }));
    return { ...read, page };
  },
});

type Execution = Infer<typeof execution>;

/** The receiver's own executions, which a stream to this deployment would report back each
 * delivery. */
/** The characters of a failure's message kept: its code and first line, not its stack. */
const ERROR = 300;

const RECEIVER = new Set(["telemetry:executed", "POST /telemetry/executions"]);

/** A log stream's `function_execution` event, or `undefined` for any other event or the
 * receiver's own. */
function decodeExecution(input: unknown): Execution | undefined {
  const event = object(input);
  if (event?.topic !== "function_execution") return undefined;
  const fn = object(event.function);
  if (typeof fn?.path === "string" && RECEIVER.has(fn.path)) return undefined;
  const usage = object(event.usage);
  const occ = object(event.occ_info);
  const { timestamp, status, error_message, execution_time_ms } = event;
  if (
    typeof fn?.request_id !== "string" ||
    typeof fn.path !== "string" ||
    typeof fn.type !== "string" ||
    typeof status !== "string" ||
    typeof timestamp !== "number" ||
    typeof execution_time_ms !== "number"
  )
    return undefined;
  const number = (value: unknown) => (typeof value === "number" ? value : undefined);
  const string = (value: unknown) => (typeof value === "string" ? value : undefined);
  // Convex's documentation puts a mutation's retry count and queue length on the event; a webhook
  // of backend precompiled-2026-12-17 sends both under `function`.
  const retries = number(fn.mutation_retry_count) ?? number(event.mutation_retry_count);
  return {
    requestId: fn.request_id,
    path: fn.path,
    componentPath: string(fn.component_path),
    runtime: string(fn.runtime),
    cached: typeof fn.cached === "boolean" ? fn.cached : undefined,
    type: fn.type,
    status,
    error: string(error_message)?.slice(0, ERROR),
    runReason: string(event.run_reason),
    mutationQueueLength: number(fn.mutation_queue_length) ?? number(event.mutation_queue_length),
    start: timestamp - execution_time_ms,
    executionMs: execution_time_ms,
    userMs: number(event.user_execution_time_ms),
    retries: retries ?? 0,
    conflict:
      typeof occ?.table_name === "string" && typeof occ.write_source === "string"
        ? { table: occ.table_name, source: occ.write_source }
        : undefined,
    read: number(usage?.database_read_documents) ?? 0,
    written: number(usage?.database_write_documents) ?? 0,
    databaseIoReadBytes: number(usage?.database_io_read_bytes),
    databaseIoWriteBytes: number(usage?.database_io_write_bytes),
    databaseWriteIndexRows: number(usage?.database_write_index_rows),
    functionArgsBytes: number(usage?.function_args_bytes),
    functionReturnsBytes: number(usage?.function_returns_bytes),
  };
}

/** The `function_execution` events of a log stream webhook's body, a JSON array of events. */
export function decodeExecutions(input: unknown): Execution[] | undefined {
  if (!Array.isArray(input)) return undefined;
  return input.flatMap((event) => decodeExecution(event) ?? []);
}

/** One webhook delivery's function executions; a delivery the stream sends again adds nothing. */
export const executed = internalMutation({
  args: { executions: v.array(execution) },
  returns: v.null(),
  handler: async (ctx, { executions }) => {
    for (const each of executions) {
      let known = false;
      for await (const { componentPath, path, start } of ctx.db
        .query("executions")
        .withIndex("by_request", (q) => q.eq("requestId", each.requestId)))
        if (componentPath === each.componentPath && path === each.path && start === each.start) {
          known = true;
          break;
        }
      if (!known) await ctx.db.insert("executions", each);
    }
    return null;
  },
});

/** An `executions` row, as {@link executions} returns it. */
const ran = execution.extend({ _id: v.id("executions"), _creationTime: v.number() });

/**
 * The function executions that started in the window, a page at a time, raw so a caller merges
 * pages into one window's percentiles ({@link summary}).
 */
export const executions = internalQuery({
  args: { ...within, paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(ran),
  handler: async (ctx, { since, until, paginationOpts }) =>
    await ctx.db
      .query("executions")
      .withIndex("by_start", (q) => q.gte("start", since).lt("start", until ?? Infinity))
      .paginate(paginationOpts),
});

/**
 * One query's page as large as Convex lets it return: an array of at most 8,192 items, and fewer
 * bytes read than a function's 16 MiB result, with a 1 MiB document of headroom
 * (https://docs.convex.dev/production/state/limits).
 */
const LARGEST = { numItems: 8192, maximumBytesRead: 15 * 2 ** 20 };

const quantiles = v.object({ count: v.number(), p50: v.number(), p95: v.number() });

/** The sizes of an execution {@link summary} reports the median of. */
const SIZES = [
  "read",
  "written",
  "databaseIoReadBytes",
  "databaseIoWriteBytes",
  "databaseWriteIndexRows",
  "functionArgsBytes",
  "functionReturnsBytes",
] as const;

/** The count, p50 and p95 of `samples`, sorted in place. */
function quantiled(samples: number[]): { count: number; p50: number; p95: number } {
  samples.sort((a, b) => a - b);
  const at = (q: number) =>
    samples[Math.min(samples.length - 1, Math.floor(q * samples.length))] ?? 0;
  return { count: samples.length, p50: at(0.5), p95: at(0.95) };
}

/** What a set of executions of one function of one component added up to. */
type Group = {
  componentPath: string | undefined;
  path: string;
  runtime: string | undefined;
  runs: Infer<typeof ran>[];
};

/** The median of the samples present, or `undefined` for none. */
function median(samples: (number | undefined)[]): number | undefined {
  const present = samples.flatMap((each) => each ?? []);
  return present.length === 0 ? undefined : quantiled(present).p50;
}

/**
 * The window's percentiles, over every page of {@link spans} and {@link executions} read in turn:
 * the count, p50 and p95 in milliseconds of each span name's duration on each platform and of
 * each of its events' offset from the span's start, as the row `<span> <event>`; per function of
 * each component, its executions' server time, retries, write conflicts, cached answers, run
 * reasons, longest mutation queue and median sizes; and each component's executions and server
 * time in all, the application's own under `""`. A call one function makes into a component
 * inside its own transaction is no execution of its own, so its time is its caller's.
 */
export const summary = internalAction({
  args: within,
  returns: v.object({
    spans: v.array(v.object({ name: v.string(), platform: v.string(), ...quantiles.fields })),
    executions: v.array(
      v.object({
        componentPath: v.optional(v.string()),
        path: v.string(),
        runtime: v.optional(v.string()),
        ...quantiles.fields,
        userP50: v.optional(v.number()),
        retries: v.number(),
        conflicts: v.number(),
        cached: v.number(),
        runReasons: v.record(v.string(), v.number()),
        mutationQueueLength: v.optional(v.number()),
        p50Sizes: v.record(v.string(), v.number()),
      }),
    ),
    components: v.array(
      v.object({ componentPath: v.string(), count: v.number(), executionMs: v.number() }),
    ),
  }),
  handler: async (ctx, args) => {
    const spanned = new Map<string, { name: string; platform: string; samples: number[] }>();
    const sample = (name: string, platform: string, value: number) => {
      const key = JSON.stringify([name, platform]);
      const group = spanned.get(key) ?? { name, platform, samples: [] };
      group.samples.push(value);
      spanned.set(key, group);
    };
    for (let cursor: string | null = null, done = false; !done;) {
      const read: PaginationResult<Spanned> = await ctx.runQuery(internal.telemetry.spans, {
        ...args,
        paginationOpts: { ...LARGEST, cursor },
      });
      for (const { name, platform, duration, events } of read.page) {
        sample(name, platform, duration);
        for (const event of events) sample(`${name} ${event.name}`, platform, event.offset);
      }
      ({ continueCursor: cursor, isDone: done } = read);
    }
    const groups = new Map<string, Group>();
    const components = new Map<string, { count: number; executionMs: number }>();
    for (let cursor: string | null = null, done = false; !done;) {
      const read: PaginationResult<Infer<typeof ran>> = await ctx.runQuery(
        internal.telemetry.executions,
        { ...args, paginationOpts: { ...LARGEST, cursor } },
      );
      for (const run of read.page) {
        const { componentPath, path, runtime, executionMs } = run;
        const key = JSON.stringify([componentPath ?? "", path]);
        const group = groups.get(key) ?? { componentPath, path, runtime, runs: [] };
        group.runs.push(run);
        groups.set(key, group);
        const component = components.get(componentPath ?? "") ?? { count: 0, executionMs: 0 };
        component.count += 1;
        component.executionMs += executionMs;
        components.set(componentPath ?? "", component);
      }
      ({ continueCursor: cursor, isDone: done } = read);
    }
    return {
      spans: [...spanned.values()]
        .map(({ name, platform, samples }) => ({ name, platform, ...quantiled(samples) }))
        .sort((a, b) => a.name.localeCompare(b.name) || a.platform.localeCompare(b.platform)),
      executions: [...groups.values()]
        .map(({ componentPath, path, runtime, runs }) => {
          const reasons: Record<string, number> = {};
          for (const { runReason } of runs)
            if (runReason !== undefined) reasons[runReason] = (reasons[runReason] ?? 0) + 1;
          const sizes: Record<string, number> = {};
          for (const size of SIZES) {
            const value = median(runs.map((run) => run[size]));
            if (value !== undefined) sizes[size] = value;
          }
          const queued = runs.flatMap((run) => run.mutationQueueLength ?? []);
          return {
            componentPath,
            path,
            runtime,
            ...quantiled(runs.map((run) => run.executionMs)),
            userP50: median(runs.map((run) => run.userMs)),
            retries: runs.reduce((sum, run) => sum + run.retries, 0),
            conflicts: runs.filter((run) => run.conflict !== undefined).length,
            cached: runs.filter((run) => run.cached === true).length,
            runReasons: reasons,
            mutationQueueLength:
              queued.length === 0 ? undefined : queued.reduce((a, b) => Math.max(a, b)),
            p50Sizes: sizes,
          };
        })
        .sort(
          (a, b) =>
            (a.componentPath ?? "").localeCompare(b.componentPath ?? "") ||
            a.path.localeCompare(b.path),
        ),
      components: [...components]
        .map(([componentPath, total]) => ({ componentPath, ...total }))
        .sort((a, b) => a.componentPath.localeCompare(b.componentPath)),
    };
  },
});

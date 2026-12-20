import {
  type PaginationResult,
  paginationOptsValidator,
  paginationResultValidator,
} from "convex/server";
import { v } from "convex/values";

import { internal } from "./_generated/api";
import { internalAction, internalMutation, internalQuery } from "./_generated/server";
import { spanAttribute, spanEvent } from "./schema";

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
  return { name, start, end, ...(error === undefined ? {} : { error }), attributes, events };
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

/** An execution as {@link executions} returns it. */
type Ran = { path: string; executionMs: number; retries: number; conflicted: boolean };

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
      .withIndex("by_start", (q) =>
        until === undefined ? q.gte("start", since) : q.gte("start", since).lt("start", until),
      )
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

type Execution = {
  requestId: string;
  path: string;
  type: string;
  status: string;
  error?: string;
  start: number;
  executionMs: number;
  userMs?: number;
  retries: number;
  conflict?: { table: string; source: string };
  read: number;
  written: number;
};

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
  const {
    timestamp,
    status,
    error_message,
    execution_time_ms,
    user_execution_time_ms,
    mutation_retry_count,
  } = event;
  if (
    typeof fn?.request_id !== "string" ||
    typeof fn.path !== "string" ||
    typeof fn.type !== "string" ||
    typeof status !== "string" ||
    typeof timestamp !== "number" ||
    typeof execution_time_ms !== "number"
  )
    return undefined;
  const count = (value: unknown) => (typeof value === "number" ? value : 0);
  return {
    requestId: fn.request_id,
    path: fn.path,
    type: fn.type,
    status,
    ...(typeof error_message === "string" ? { error: error_message.slice(0, ERROR) } : {}),
    start: timestamp - execution_time_ms,
    executionMs: execution_time_ms,
    ...(typeof user_execution_time_ms === "number" ? { userMs: user_execution_time_ms } : {}),
    retries: count(mutation_retry_count),
    ...(typeof occ?.table_name === "string" && typeof occ.write_source === "string"
      ? { conflict: { table: occ.table_name, source: occ.write_source } }
      : {}),
    read: count(usage?.database_read_documents),
    written: count(usage?.database_write_documents),
  };
}

/** The `function_execution` events of a log stream webhook's body, a JSON array of events. */
export function decodeExecutions(input: unknown): Execution[] | undefined {
  if (!Array.isArray(input)) return undefined;
  return input.flatMap((event) => decodeExecution(event) ?? []);
}

const execution = v.object({
  requestId: v.string(),
  path: v.string(),
  type: v.string(),
  status: v.string(),
  error: v.optional(v.string()),
  start: v.number(),
  executionMs: v.number(),
  userMs: v.optional(v.number()),
  retries: v.number(),
  conflict: v.optional(v.object({ table: v.string(), source: v.string() })),
  read: v.number(),
  written: v.number(),
});

/** One webhook delivery's function executions; a delivery the stream sends again adds nothing. */
export const executed = internalMutation({
  args: { executions: v.array(execution) },
  returns: v.null(),
  handler: async (ctx, { executions }) => {
    for (const each of executions) {
      let known = false;
      for await (const { path, start } of ctx.db
        .query("executions")
        .withIndex("by_request", (q) => q.eq("requestId", each.requestId)))
        if (path === each.path && start === each.start) {
          known = true;
          break;
        }
      if (!known) await ctx.db.insert("executions", each);
    }
    return null;
  },
});

/**
 * The function executions that started in the window, a page at a time: each one's path, server
 * time in milliseconds, retries and whether a write conflict retried it, raw so a caller merges
 * pages into one window's percentiles ({@link summary}).
 */
export const executions = internalQuery({
  args: { ...within, paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(
    v.object({
      path: v.string(),
      executionMs: v.number(),
      retries: v.number(),
      conflicted: v.boolean(),
    }),
  ),
  handler: async (ctx, { since, until, paginationOpts }) => {
    const read = await ctx.db
      .query("executions")
      .withIndex("by_start", (q) =>
        until === undefined ? q.gte("start", since) : q.gte("start", since).lt("start", until),
      )
      .paginate(paginationOpts);
    const page = read.page.map(({ path, executionMs, retries, conflict }) => ({
      path,
      executionMs,
      retries,
      conflicted: conflict !== undefined,
    }));
    return { ...read, page };
  },
});

/** Convex's per-transaction read limits (https://docs.convex.dev/production/state/limits). */
const READ = { documents: 32_000, bytes: 16 * 2 ** 20 };

/** One query's page as large as Convex lets it read, with one row of headroom. */
const LARGEST = { numItems: READ.documents - 1, maximumBytesRead: READ.bytes - 2 ** 20 };

const quantiles = v.object({ count: v.number(), p50: v.number(), p95: v.number() });

/** The count, p50 and p95 of `samples`, sorted in place. */
function quantiled(samples: number[]): { count: number; p50: number; p95: number } {
  samples.sort((a, b) => a - b);
  const at = (q: number) =>
    samples[Math.min(samples.length - 1, Math.floor(q * samples.length))] ?? 0;
  return { count: samples.length, p50: at(0.5), p95: at(0.95) };
}

/**
 * The window's percentiles, over every page of {@link spans} and {@link executions} read in turn:
 * the count, p50 and p95 in milliseconds of each span name's duration on each platform and of
 * each of its events' offset from the span's start, as the row `<span> <event>`; and per function
 * path, its executions' server time, retries and write conflicts.
 */
export const summary = internalAction({
  args: within,
  returns: v.object({
    spans: v.array(v.object({ name: v.string(), platform: v.string(), ...quantiles.fields })),
    executions: v.array(
      v.object({
        path: v.string(),
        ...quantiles.fields,
        retries: v.number(),
        conflicts: v.number(),
      }),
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
    const ran = new Map<string, { durations: number[]; retries: number; conflicts: number }>();
    for (let cursor: string | null = null, done = false; !done;) {
      const read: PaginationResult<Ran> = await ctx.runQuery(internal.telemetry.executions, {
        ...args,
        paginationOpts: { ...LARGEST, cursor },
      });
      for (const { path, executionMs, retries, conflicted } of read.page) {
        const group = ran.get(path) ?? { durations: [], retries: 0, conflicts: 0 };
        group.durations.push(executionMs);
        group.retries += retries;
        group.conflicts += conflicted ? 1 : 0;
        ran.set(path, group);
      }
      ({ continueCursor: cursor, isDone: done } = read);
    }
    return {
      spans: [...spanned.values()]
        .map(({ name, platform, samples }) => ({ name, platform, ...quantiled(samples) }))
        .sort((a, b) => a.name.localeCompare(b.name) || a.platform.localeCompare(b.platform)),
      executions: [...ran]
        .map(([path, { durations, retries, conflicts }]) => ({
          path,
          ...quantiled(durations),
          retries,
          conflicts,
        }))
        .sort((a, b) => a.path.localeCompare(b.path)),
    };
  },
});

import { paginationResultValidator } from "convex/server";
import { v } from "convex/values";

import { internalMutation, internalQuery } from "./_generated/server";
import { readable } from "./lib/room";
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

/**
 * The count and the p50 and p95, in milliseconds, of each span name's duration on each platform,
 * and of each of its events' offset from the span's start, as the row `<span> <event>`: over the
 * spans from `since`, as many as one query may read, with the cursor that reads the rest.
 */
export const summary = internalQuery({
  args: {
    since: v.number(),
    until: v.optional(v.number()),
    cursor: v.union(v.string(), v.null()),
  },
  returns: paginationResultValidator(
    v.object({
      name: v.string(),
      platform: v.string(),
      count: v.number(),
      p50: v.number(),
      p95: v.number(),
    }),
  ),
  handler: async (ctx, { since, until, cursor }) => {
    const read = await ctx.db
      .query("telemetry")
      .withIndex("by_start", (q) =>
        until === undefined ? q.gte("start", since) : q.gte("start", since).lt("start", until),
      )
      .paginate(await readable(ctx, cursor));
    const groups = new Map<string, { name: string; platform: string; samples: number[] }>();
    const sample = (name: string, platform: string, value: number) => {
      const key = JSON.stringify([name, platform]);
      const group = groups.get(key) ?? { name, platform, samples: [] };
      group.samples.push(value);
      groups.set(key, group);
    };
    for (const { name, platform, duration, events } of read.page) {
      sample(name, platform, duration);
      for (const event of events) sample(`${name} ${event.name}`, platform, event.offset);
    }
    const page = [...groups.values()]
      .map(({ name, platform, samples }) => {
        samples.sort((a, b) => a - b);
        const at = (q: number) =>
          samples[Math.min(samples.length - 1, Math.floor(q * samples.length))] ?? 0;
        return { name, platform, count: samples.length, p50: at(0.5), p95: at(0.95) };
      })
      .sort((a, b) => a.name.localeCompare(b.name) || a.platform.localeCompare(b.platform));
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
        if (path === each.path && start === each.start) known = true;
      if (!known) await ctx.db.insert("executions", each);
    }
    return null;
  },
});

/**
 * Per function path: the executions, their p50 and p95 server time, retries and conflicts, over
 * the executions from `since`, as many as one query may read, with the cursor that reads the rest.
 */
export const executions = internalQuery({
  args: {
    since: v.number(),
    until: v.optional(v.number()),
    cursor: v.union(v.string(), v.null()),
  },
  returns: paginationResultValidator(
    v.object({
      path: v.string(),
      count: v.number(),
      p50: v.number(),
      p95: v.number(),
      retries: v.number(),
      conflicts: v.number(),
    }),
  ),
  handler: async (ctx, { since, until, cursor }) => {
    const read = await ctx.db
      .query("executions")
      .withIndex("by_start", (q) =>
        until === undefined ? q.gte("start", since) : q.gte("start", since).lt("start", until),
      )
      .paginate(await readable(ctx, cursor));
    const groups = new Map<string, { durations: number[]; retries: number; conflicts: number }>();
    for (const { path, executionMs, retries, conflict } of read.page) {
      const group = groups.get(path) ?? { durations: [], retries: 0, conflicts: 0 };
      group.durations.push(executionMs);
      group.retries += retries;
      group.conflicts += conflict === undefined ? 0 : 1;
      groups.set(path, group);
    }
    const page = [...groups]
      .map(([path, { durations, retries, conflicts }]) => {
        durations.sort((a, b) => a - b);
        const at = (q: number) =>
          durations[Math.min(durations.length - 1, Math.floor(q * durations.length))] ?? 0;
        return { path, count: durations.length, p50: at(0.5), p95: at(0.95), retries, conflicts };
      })
      .sort((a, b) => a.path.localeCompare(b.path));
    return { ...read, page };
  },
});

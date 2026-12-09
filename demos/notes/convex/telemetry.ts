import { v } from "convex/values";

import { internalMutation, internalQuery } from "./_generated/server";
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
 * and of each of its events' offset from the span's start, as the row `<span> <event>`.
 */
export const summary = internalQuery({
  args: { since: v.number(), until: v.optional(v.number()) },
  returns: v.array(
    v.object({
      name: v.string(),
      platform: v.string(),
      count: v.number(),
      p50: v.number(),
      p95: v.number(),
    }),
  ),
  handler: async (ctx, { since, until }) => {
    const rows = await ctx.db
      .query("telemetry")
      .withIndex("by_start", (q) =>
        until === undefined ? q.gte("start", since) : q.gte("start", since).lt("start", until),
      )
      .collect();
    const groups = new Map<string, { name: string; platform: string; samples: number[] }>();
    const sample = (name: string, platform: string, value: number) => {
      const key = JSON.stringify([name, platform]);
      const group = groups.get(key) ?? { name, platform, samples: [] };
      group.samples.push(value);
      groups.set(key, group);
    };
    for (const { name, platform, duration, events } of rows) {
      sample(name, platform, duration);
      for (const event of events) sample(`${name} ${event.name}`, platform, event.offset);
    }
    return [...groups.values()]
      .map(({ name, platform, samples }) => {
        samples.sort((a, b) => a - b);
        const at = (q: number) =>
          samples[Math.min(samples.length - 1, Math.floor(q * samples.length))] ?? 0;
        return { name, platform, count: samples.length, p50: at(0.5), p95: at(0.95) };
      })
      .sort((a, b) => a.name.localeCompare(b.name) || a.platform.localeCompare(b.platform));
  },
});

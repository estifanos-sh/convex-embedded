import type { Span } from "../../runtime/trace";
import { count, tick } from "./replication";

export interface EmbeddedDevtoolsPerformanceBucket {
  startedAt: number;
  wakeRequests: number;
  ticks: number;
  transportOnlyTicks: number;
  errors: number;
  queueDepthLast: number;
  queueDepthMax: number;
  queueDepthSum: number;
  mutationCount: number;
  mutationErrors: number;
  mutationDurationSumMs: number;
  mutationDurationMaxMs: number;
}

export interface EmbeddedDevtoolsPerformance {
  bucketCount: number;
  currentBucketAgeMs: number;
  buckets: EmbeddedDevtoolsPerformanceBucket[];
}

type Bucket = EmbeddedDevtoolsPerformanceBucket;

const WINDOW_MS = 60_000;
const MAX_BUCKETS = 3;

/** Sixty-second buckets of closed `remote.tick` and `client.mutation` spans. */
export class PerformanceWindow {
  private buckets: Bucket[] = [];
  private view: EmbeddedDevtoolsPerformance = emptyPerformance();

  /** Whether the span counted: only a closed `remote.tick` or `client.mutation` does. */
  record(span: Span, at: number): boolean {
    if (span.end === undefined || !(tick(span) || span.name === "client.mutation")) return false;
    const startedAt = bucketStart(at);
    this.rotateTo(startedAt);
    const bucket = this.buckets.find((candidate) => candidate.startedAt === startedAt);
    if (bucket === undefined) return false;
    if (tick(span)) {
      const attributes = span.attributes;
      bucket.wakeRequests += count(attributes, "wake_count");
      bucket.ticks++;
      const depth =
        count(attributes, "queued.inflight") +
        count(attributes, "queued.mutations") +
        count(attributes, "queued.scope") +
        count(attributes, "queued.settlements") +
        count(attributes, "queued.uploads");
      bucket.queueDepthLast = depth;
      bucket.queueDepthMax = Math.max(bucket.queueDepthMax, depth);
      bucket.queueDepthSum += depth;
      if (!progress(span)) bucket.transportOnlyTicks++;
      if (span.error !== undefined) bucket.errors++;
    } else {
      bucket.mutationCount++;
      if (span.error !== undefined) bucket.mutationErrors++;
      const duration = span.end - span.start;
      bucket.mutationDurationSumMs += duration;
      bucket.mutationDurationMaxMs = Math.max(bucket.mutationDurationMaxMs, duration);
    }
    this.view = emptyPerformance();
    return true;
  }

  read(now: number): EmbeddedDevtoolsPerformance {
    if (this.buckets.length === 0) return this.view;
    const startedAt = bucketStart(now);
    this.rotateTo(startedAt);
    if (
      this.view.bucketCount === this.buckets.length &&
      this.view.buckets[0]?.startedAt === startedAt
    ) {
      return this.view;
    }
    this.view = this.readView(now);
    return this.view;
  }

  clear(): void {
    this.buckets = [];
    this.view = emptyPerformance();
  }

  private rotateTo(startedAt: number): void {
    const current = this.buckets.at(-1);
    if (current === undefined) {
      this.buckets.push(emptyBucket(startedAt));
      return;
    }
    if (startedAt <= current.startedAt) return;
    const steps = Math.floor((startedAt - current.startedAt) / WINDOW_MS);
    if (steps >= MAX_BUCKETS) {
      this.buckets = [
        emptyBucket(startedAt - 2 * WINDOW_MS),
        emptyBucket(startedAt - WINDOW_MS),
        emptyBucket(startedAt),
      ];
      this.view = emptyPerformance();
      return;
    }
    for (let step = 1; step <= steps; step++) {
      this.buckets.push(emptyBucket(current.startedAt + step * WINDOW_MS));
    }
    this.buckets = this.buckets.slice(-MAX_BUCKETS);
    this.view = emptyPerformance();
  }

  private readView(now: number): EmbeddedDevtoolsPerformance {
    const current = this.buckets.at(-1);
    if (current === undefined) return emptyPerformance();
    const buckets = this.buckets
      .slice(-MAX_BUCKETS)
      .reverse()
      .map((bucket) => ({ ...bucket }));
    return {
      bucketCount: buckets.length,
      currentBucketAgeMs: Math.max(0, now - current.startedAt),
      buckets,
    };
  }
}

/** Sent and received bytes are transport, not progress; only applied state counts. */
export function progress(span: Span): boolean {
  return (
    count(span.attributes, "pull.snapshots") > 0 ||
    count(span.attributes, "pull.changes") > 0 ||
    count(span.attributes, "rows_applied") > 0 ||
    count(span.attributes, "push.accepted") > 0 ||
    span.events.some((event) => event.name === "conflict")
  );
}

export function emptyPerformance(): EmbeddedDevtoolsPerformance {
  return { bucketCount: 0, currentBucketAgeMs: 0, buckets: [] };
}

function bucketStart(at: number): number {
  return Math.floor(at / WINDOW_MS) * WINDOW_MS;
}

function emptyBucket(startedAt: number): Bucket {
  return {
    startedAt,
    wakeRequests: 0,
    ticks: 0,
    transportOnlyTicks: 0,
    errors: 0,
    queueDepthLast: 0,
    queueDepthMax: 0,
    queueDepthSum: 0,
    mutationCount: 0,
    mutationErrors: 0,
    mutationDurationSumMs: 0,
    mutationDurationMaxMs: 0,
  };
}

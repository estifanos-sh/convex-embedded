import type { EmbeddedOperationEvent, EmbeddedRemoteEvent } from "../../runtime/events";

export interface EmbeddedDevtoolsPerformanceBucket {
  startedAt: number;
  wakeRequests: number;
  localProgressWakeRequests: number;
  ticks: number;
  transportOnlyTicks: number;
  errors: number;
  offline: number;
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

export class PerformanceWindow {
  private buckets: Bucket[] = [];
  private view: EmbeddedDevtoolsPerformance = emptyPerformance();

  record(event: EmbeddedRemoteEvent | EmbeddedOperationEvent, at: number): void {
    const startedAt = bucketStart(at);
    this.rotateTo(startedAt);
    const bucket = this.buckets.find((candidate) => candidate.startedAt === startedAt);
    if (bucket === undefined) return;
    if (event.type === "remote") {
      bucket.wakeRequests += event.wakeCount ?? 0;
      bucket.localProgressWakeRequests += event.localProgressWakeCount ?? 0;
      if (event.tick !== undefined) {
        bucket.ticks++;
        const pending = event.tick.pending;
        if (pending !== undefined) {
          const depth =
            pending.inflight +
            pending.mutations +
            pending.scope +
            pending.settlements +
            pending.uploads;
          bucket.queueDepthLast = depth;
          bucket.queueDepthMax = Math.max(bucket.queueDepthMax, depth);
          bucket.queueDepthSum += depth;
        }
        if (!hasApplicationProgress(event.tick)) bucket.transportOnlyTicks++;
      }
      if (event.status === "error" || event.error !== undefined) bucket.errors++;
      if (event.status === "offline") bucket.offline++;
    } else if (event.phase === "finish" && event.kind === "mutation") {
      bucket.mutationCount++;
      if (event.status === "error" || event.error !== undefined) bucket.mutationErrors++;
      const duration = event.timing?.totalMs ?? event.durationMs;
      if (duration !== undefined && Number.isFinite(duration) && duration >= 0) {
        bucket.mutationDurationSumMs += duration;
        bucket.mutationDurationMaxMs = Math.max(bucket.mutationDurationMaxMs, duration);
      }
    }
    this.view = emptyPerformance();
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

export function hasApplicationProgress(tick: NonNullable<EmbeddedRemoteEvent["tick"]>): boolean {
  return (
    (tick.pullSnapshots ?? 0) > 0 ||
    (tick.pullChangesApplied ?? 0) > 0 ||
    tick.rowsApplied > 0 ||
    tick.pushAccepted > 0 ||
    (tick.changedResults?.length ?? 0) > 0 ||
    tick.retainedRevisions > 0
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
    localProgressWakeRequests: 0,
    ticks: 0,
    transportOnlyTicks: 0,
    errors: 0,
    offline: 0,
    queueDepthLast: 0,
    queueDepthMax: 0,
    queueDepthSum: 0,
    mutationCount: 0,
    mutationErrors: 0,
    mutationDurationSumMs: 0,
    mutationDurationMaxMs: 0,
  };
}

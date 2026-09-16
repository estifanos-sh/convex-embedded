import type { HostedRemoteTickTotals } from "../../testkit/browser/hostedPage.js";
import type { BenchStats } from "./stats.js";

export interface BrowserLatencyBenchOptions {
  iterations: number;
  latencyP99BudgetMs: number;
  out?: string;
  profile: "full" | "smoke";
  rowCounts: number[];
  tabs: Array<"one" | "two">;
  warmups: number;
}

export interface BrowserStartupBenchOptions {
  iterations: number;
  out?: string;
  warmups: number;
}

export interface BrowserStartupPhaseTimings {
  opfsRegisterMs?: number;
  openSetupMs: number;
  storeWalWriteMs?: number;
  storeOpenMs?: number;
  storeSetupMs?: number;
  wasmBeforeInitMs?: number;
  wasmFetchMs?: number;
  wasmInstantiateMs?: number;
  wasmLoadMs?: number;
}

export interface BrowserScaleBenchOptions {
  clients: number;
  durationMs: number;
  out?: string;
  rows: number;
}

export interface HostedScaleBenchOptions {
  clients: number;
  out?: string;
  remoteUrl: string;
  revs: number;
  skipRevList?: boolean;
  timeoutMs?: number;
  writes: number;
}

export interface HostedReconnectVolumeBenchOptions {
  clients: number;
  deployment: string;
  out?: string;
  remoteUrl: string;
  revs: number;
  skipRevList?: boolean;
  timeoutMs?: number;
}

export interface BrowserLatencyBenchScenario {
  devtoolsOpen: boolean;
  rowCount: number;
  tabs: "one" | "two";
  watchActive: boolean;
}

/** Runtime phase breakdown for one mutation; present only when devtools timing is enabled. */
export interface BrowserLatencyBenchTiming {
  argsEncodeMs: number;
  batchMs: number;
  beginMs: number;
  commitMs: number;
  handlerMs: number;
  notifyMs: number;
  prepareMs: number;
  resultEncodeMs: number;
  totalMs: number;
}

/** One worker span inside a sample's window; `seenAt` is its main-thread arrival time. */
export interface BrowserLatencyBenchSpan {
  at: number;
  durationMs: number;
  name: string;
  phase: string;
  seenAt: number;
}

export interface BrowserLatencyBenchSample {
  commitMs: number;
  envelopeMs: number;
  measuredMs: number;
  notifyMs: number;
  operation: string;
  outsideRuntimeMs: number;
  totalRuntimeMs: number;
  /** Spans observed between this mutation's request and its resolution, capped per sample. */
  spans?: BrowserLatencyBenchSpan[];
  timing?: BrowserLatencyBenchTiming;
}

export interface BrowserLatencyBenchResult extends BrowserLatencyBenchScenario {
  observedRows: number;
  samples: BrowserLatencyBenchSample[];
  seedMs: number;
  summaries: {
    argsEncodeMs: BenchStats;
    batchMs: BenchStats;
    beginMs: BenchStats;
    commitMs: BenchStats;
    envelopeMs: BenchStats;
    handlerMs: BenchStats;
    measuredMs: BenchStats;
    notifyMs: BenchStats;
    outsideRuntimeMs: BenchStats;
    prepareMs: BenchStats;
    resultEncodeMs: BenchStats;
    spanMs: BenchStats;
    totalRuntimeMs: BenchStats;
  };
  suspicious: string[];
}

export interface BrowserLatencyBenchReport {
  browser: string;
  generatedAt: string;
  iterations: number;
  latencyP99BudgetMs: number;
  notes: string[];
  profile: "full" | "smoke";
  results: BrowserLatencyBenchResult[];
  rowCounts: number[];
  tabs: Array<"one" | "two">;
  warmups: number;
}

export interface BrowserStartupBenchSample {
  closeMs: number;
  constructMs: number;
  firstQueryMs: number;
  importMs: number;
  operation: "attach" | "cold" | "reopen";
  phaseMs: BrowserStartupPhaseTimings;
  readyQueryMs: number;
  totalMs: number;
}

export interface BrowserStartupBenchResult {
  leaderReadyMs?: number;
  operation: "attach" | "cold" | "reopen";
  samples: BrowserStartupBenchSample[];
  summaries: {
    closeMs: BenchStats;
    constructMs: BenchStats;
    firstQueryMs: BenchStats;
    importMs: BenchStats;
    opfsRegisterMs: BenchStats;
    openSetupMs: BenchStats;
    readyQueryMs: BenchStats;
    storeWalWriteMs: BenchStats;
    storeOpenMs: BenchStats;
    storeSetupMs: BenchStats;
    totalMs: BenchStats;
    wasmBeforeInitMs: BenchStats;
    wasmFetchMs: BenchStats;
    wasmInstantiateMs: BenchStats;
    wasmLoadMs: BenchStats;
  };
}

export interface BrowserStartupBenchReport {
  browser: string;
  generatedAt: string;
  iterations: number;
  notes: string[];
  results: BrowserStartupBenchResult[];
  warmups: number;
}

export interface BrowserScaleBenchSample {
  max: number;
  mean: number;
  min: number;
  p50: number;
  p90: number;
  p95: number;
  p99: number;
  samples: number;
}

export interface BrowserScaleBenchReport {
  browser: string;
  clients: number;
  durationMs: number;
  finalTitle: string;
  generatedAt: string;
  notes: string[];
  observerFinalTitles: Array<string | null>;
  observerUpdates: number[];
  rows: number;
  results: {
    allObserversSawFinal: boolean;
    fanoutWrites: number;
    seedMs: BrowserScaleBenchSample;
    startupMs: BrowserScaleBenchSample;
    streamConvergenceMs: BrowserScaleBenchSample;
    writeMs: BrowserScaleBenchSample;
  };
}

export interface HostedScaleBenchReport {
  browser: string;
  clients: number;
  finalTitle: string;
  generatedAt: string;
  notes: string[];
  observerFinalTitles: Array<string | null>;
  observerRevCounts: Array<number | null>;
  observerStorageIds: string[];
  remoteTicks: {
    pullAttempted: number;
    pushAccepted: number;
    pushAttempted: number;
    pushConflicts: number;
    pushRebases: number;
    pushFailed: number;
    received: number;
    retainedRevisions: number;
    rowsApplied: number;
    sent: number;
    storeJobs: number;
  };
  revs: number;
  results: {
    allObserversSawFinal: boolean;
    fanoutWrites: number;
    remotePullMs: BrowserScaleBenchSample;
    remotePushMs: BrowserScaleBenchSample;
    revCount: number | null;
    revCreateMs: BrowserScaleBenchSample;
    revCycleMs: BrowserScaleBenchSample;
    revListSkipped: boolean;
    revWriteMs: BrowserScaleBenchSample;
    streamConvergenceMs: BrowserScaleBenchSample;
    writeMs: BrowserScaleBenchSample;
  };
  runId: string;
  writes: number;
}

export interface HostedReconnectVolumeBenchReport {
  browser: string;
  clientFinalTitles: Array<string | null>;
  clientStorageIds: string[];
  clients: number;
  foregroundTitle: string;
  generatedAt: string;
  notes: string[];
  observerFinalTitle: string | null;
  observerStorageId: string;
  remoteTicks: {
    observer: HostedRemoteTickTotals;
    total: HostedRemoteTickTotals;
    writer: HostedRemoteTickTotals;
  };
  revs: number;
  runId: string;
  seedTitle: string;
  volumeFinalTitle: string;
  writerFinalTitle: string | null;
  writerStorageId: string;
  results: {
    finalConvergenceCorrect: boolean;
    firstLocalQueryMs: BrowserScaleBenchSample;
    foregroundDocWriteMs: BrowserScaleBenchSample;
    foregroundRevCreateMs: BrowserScaleBenchSample;
    localRowCountAtFirstQuery: number;
    localTitleAtFirstQuery: string | null;
    reconnectStartToFirstRemoteEventMs: BrowserScaleBenchSample;
    reconnectStartToConvergenceMs: BrowserScaleBenchSample;
    hostedRevFirstReadMs: BrowserScaleBenchSample;
    hostedRevReadMs: BrowserScaleBenchSample;
    hostedSeedVisible: boolean;
    localRevCount: number | null;
    remotePullMs: BrowserScaleBenchSample;
    revListSkipped: boolean;
    streamConvergenceMs: BrowserScaleBenchSample;
    storeJobs: number;
    offlineRevCreateMs: BrowserScaleBenchSample;
    offlineWriteMs: BrowserScaleBenchSample;
    seedMs: BrowserScaleBenchSample;
  };
}

export interface BrowserScalePageState {
  readonly latestTitle: string | null;
  readonly updateCount: number;
  run(durationMs: number): Promise<{
    fanoutWrites: number;
    finalTitle: string;
    writeMs: BrowserScaleBenchSample;
  }>;
  waitForTitle(title: string): Promise<void>;
}

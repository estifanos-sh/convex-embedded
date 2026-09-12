/**
 * The playwright provider's `BrowserCommandContext` augmentation, stated locally. pnpm resolves
 * two peer variants of the test runner in this workspace, so the augmentation can land on the
 * other variant's interface; commands cast to this shape instead of depending on it.
 */
export interface PlaywrightCommandContext {
  context: import("playwright").BrowserContext;
  page: import("playwright").Page;
}

export interface BrowserLatencyBenchOptions {
  iterations: number;
  latencyP90BudgetMs: number;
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

export interface BrowserLatencyBenchSample {
  commitMs: number;
  envelopeMs: number;
  measuredMs: number;
  notifyMs: number;
  operation: string;
  outsideRuntimeMs: number;
  totalRuntimeMs: number;
}

export interface BrowserLatencyBenchResult extends BrowserLatencyBenchScenario {
  observedRows: number;
  samples: BrowserLatencyBenchSample[];
  seedMs: number;
  summaries: {
    commitMs: BenchStats;
    envelopeMs: BenchStats;
    measuredMs: BenchStats;
    notifyMs: BenchStats;
    outsideRuntimeMs: BenchStats;
    totalRuntimeMs: BenchStats;
  };
  suspicious: string[];
}

export interface BrowserLatencyBenchReport {
  browser: string;
  generatedAt: string;
  iterations: number;
  latencyP90BudgetMs: number;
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

export type HostedRemoteTickTotals = HostedScaleBenchReport["remoteTicks"];

export class HostedWaitError extends Error {
  constructor(
    label: string,
    readonly lastState: unknown,
  ) {
    super(JSON.stringify({ label, lastState }));
    this.name = "HostedWaitError";
  }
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

export interface HostedDocumentsSyncOptions {
  remoteUrl: string;
  timeoutMs?: number;
}

export interface HostedDocumentsSyncResult {
  conflictObserved: boolean;
  createIdStable: boolean;
  deviceCount: number;
  finalTitle: string;
  restoredTitle: string;
  runId: string;
  snapshotTitle: string;
}

export interface HostedDocument {
  _creationTime: number;
  _id: string;
  slug: string;
  title: string;
  updatedAt: number;
}

export interface HostedRevEntry {
  doc: HostedDocument | null;
  rev: {
    crdt: Array<{ field: string; hash: string; kind: string }>;
    deleted: boolean;
    groupId: string;
    origin: string;
    parentRevId?: string;
    rowId: string;
    revId: string;
    status: string;
    table: string;
    updatedTime: number;
  };
}

export interface HostedEventSummary {
  conflicts?: unknown[];
  degradation?: string;
  detail?: unknown;
  durationMs?: number;
  error?: string;
  name?: string;
  phase?: string;
  status?: string;
  tick?: {
    changedTables?: string[];
    pullAttempted?: number;
    pushAccepted?: number;
    pushAttempted?: number;
    pushConflicts?: number;
    pushRebases?: number;
    pushFailed?: number;
    pushed?: number;
    received?: number;
    reconnected?: boolean;
    retainedRevisions?: number;
    rowsApplied?: number;
    sent?: number;
    storeJobs?: number;
    pending?: {
      inflight: number;
      mutations: number;
      scope: number;
      settlements: number;
      uploads: number;
    };
  };
  type?: string;
}

export interface HostedDeviceStatus {
  allDevtoolsRows: HostedDocument[];
  crdtFields: Array<Record<string, unknown>>;
  devtoolsRows: HostedDocument[];
  dirtyHeads: Array<Record<string, unknown>>;
  errors: string[];
  events: HostedEventSummary[];
  idMappings: Array<Record<string, unknown>>;
  projections: Array<Record<string, unknown>>;
  remoteTickTotals: HostedRemoteTickTotals;
  revs: Record<string, HostedRevEntry["rev"][] | { error: string }>;
  rows: HostedDocument[];
  firstRemoteEventAfterLastOpenMs: number | null;
  storageId: string;
}

export interface HostedDeviceState {
  close(): Promise<void>;
  create(title: string): Promise<string>;
  allDevtoolsRows(): Promise<HostedDocument[]>;
  crdtFields(): Promise<Array<Record<string, unknown>>>;
  devtoolsRows(): Promise<HostedDocument[]>;
  dirtyHeads(): Promise<Array<Record<string, unknown>>>;
  idMappings(): Promise<Array<Record<string, unknown>>>;
  projections(): Promise<Array<Record<string, unknown>>>;
  readBody(id: string): Promise<string>;
  reopenBody(id: string): Promise<void>;
  errors: string[];
  events: HostedEventSummary[];
  getSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  one(): Promise<HostedDocument>;
  open(remoteEnabled: boolean): Promise<void>;
  openTimed(remoteEnabled: boolean): Promise<HostedOpenTiming>;
  remoteTickTotals: HostedRemoteTickTotals;
  restoreSnapshot(id: string, revId: string): Promise<HostedRevEntry | null>;
  revs(id: string): Promise<HostedRevEntry["rev"][]>;
  rows(): Promise<HostedDocument[]>;
  snapshot(id: string): Promise<HostedRevEntry | null>;
  firstRemoteEventAfterLastOpenMs(): number | null;
  setWatchDocument(id: string | null): Promise<void>;
  storageId: string;
  writeBody(id: string, body: { delete: number; index: number; insert: string }): Promise<void>;
  writeDraft(id: string, title: string): Promise<void>;
}

export type HostedWatchTarget =
  | { kind: "document"; id: string }
  | { kind: "list" }
  | { kind: "none" };

export interface HostedOpenTiming {
  firstLocalQueryMs: number;
  localRowCount: number;
  localTitle: string | null;
}

export interface BenchStats {
  max: number;
  mean: number;
  min: number;
  p50: number;
  p90: number;
}

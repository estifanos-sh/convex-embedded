import type { StorageBackend } from "./binding";
import type { StoreSetupCandidate } from "./migrations";
import type { StoreSchema } from "./types";
import { setupWorkspaceSchema } from "./workspace";

export type RunnerMode = "active" | "setup";

export interface CandidateSurface {
  prepare(schema: StoreSchema): Promise<StoreSetupCandidate>;
  copy(generation: number): Promise<CandidateStep>;
  bind(schema: StoreSchema, generation: number): Promise<void>;
  materialize(generation: number): Promise<CandidateStep>;
  complete(generation: number): Promise<void>;
  policy(schema: StoreSchema, generation: number): Promise<CandidateStep>;
  delete(generation: number): Promise<CandidateStep>;
  validate(schema: StoreSchema, generation: number): Promise<void>;
  unbind(): Promise<void>;
  finalizePrepare(schema: StoreSchema, generation: number): Promise<void>;
  finalize(schema: StoreSchema, generation: number): Promise<void>;
}

export interface CandidateStep {
  readonly done: boolean;
  readonly records: number;
}

export interface CandidateSetup<R> {
  run(runner: R): Promise<void>;
}

export interface CandidateRunnerSpec {
  readonly mode: RunnerMode;
  readonly remote: boolean;
  readonly schema: StoreSchema;
}

/** How a candidate obtains a runner: constructed for one spec and resolved once locally ready. */
export interface CandidateRunners<R> {
  open(spec: CandidateRunnerSpec): Promise<R>;
}

export interface CandidateOptions<R> {
  readonly runner: CandidateRunners<R>;
  readonly runnerSchema: StoreSchema;
  readonly targetSchema: StoreSchema;
  readonly remote: boolean;
  readonly setup?: CandidateSetup<R>;
  progress?(phase: CandidatePhase): void;
}

export type CandidatePhase =
  | "copy"
  | "cutover"
  | "finalizePrepare"
  | "materialize"
  | "policy"
  | "prepare"
  | "delete"
  | "setup"
  | "validate";

export interface CandidateOpenReport {
  readonly activeGeneration?: number;
  readonly candidateGeneration?: number;
  readonly required: boolean;
  readonly resumed: boolean;
  readonly deletedGenerations: readonly number[];
}

/**
 * The store's active generation after its setup candidate ran: either the target schema was
 * already active, or the candidate copied, migrated, validated, and cut over to it, and the
 * generations it replaced are deleted once the active runner is up.
 */
export class Candidate<R> {
  constructor(
    readonly runner: R,
    readonly report: CandidateOpenReport,
  ) {}

  static async open<R>(store: StorageBackend, options: CandidateOptions<R>): Promise<Candidate<R>> {
    const surface = store.candidate;
    if (options.setup !== undefined && surface === undefined) {
      throw new Error("This storage backend does not support candidate-bound setup.");
    }
    if (surface === undefined) {
      await store.setup(options.targetSchema);
      return new Candidate(await Candidate.active(options), {
        required: false,
        resumed: false,
        deletedGenerations: [],
      });
    }
    const drive = new Drive(surface, options);
    const prepared = await drive.prepare();
    if (prepared.required) await drive.migrate(prepared);
    else await store.setup(options.targetSchema);
    const runner = await Candidate.active(options);
    await drive.sweep();
    return new Candidate(runner, {
      activeGeneration: prepared.activeGeneration,
      candidateGeneration: prepared.generation,
      required: prepared.required,
      resumed: prepared.resumed,
      deletedGenerations: [...drive.deleted],
    });
  }

  private static active<R>(options: CandidateOptions<R>): Promise<R> {
    return options.runner.open({
      mode: "active",
      remote: options.remote,
      schema: options.runnerSchema,
    });
  }
}

/** One candidate's drive over the surface: which generations it has deleted and what it holds bound. */
class Drive<R> {
  readonly deleted = new Set<number>();
  private bound = false;

  constructor(
    private readonly surface: CandidateSurface,
    private readonly options: CandidateOptions<R>,
  ) {}

  /** Prepares the target, deleting any stale candidate the store asks to clear first. */
  async prepare(): Promise<StoreSetupCandidate> {
    for (;;) {
      const prepared = await this.surface.prepare(this.options.targetSchema);
      this.options.progress?.("prepare");
      const stale = prepared.cleanupGeneration;
      if (stale === undefined) {
        for (const past of prepared.deletedGenerations) this.deleted.add(past);
        return prepared;
      }
      await this.advance("delete", () => this.surface.delete(stale));
    }
  }

  async migrate(prepared: StoreSetupCandidate): Promise<void> {
    const { generation } = prepared;
    const { setup, targetSchema } = this.options;
    try {
      await this.advance("copy", () => this.surface.copy(generation));
      await this.advance("policy", () => this.surface.policy(targetSchema, generation));
      if (!prepared.setupComplete) {
        if (setup === undefined) {
          throw new Error(
            "The prepared store candidate requires its matching setup action; the active generation was preserved.",
          );
        }
        const workspace = setupWorkspaceSchema(prepared.sourceSchema, targetSchema);
        await this.bind(workspace, generation);
        await this.advance("materialize", () => this.surface.materialize(generation));
        const runner = await this.options.runner.open({
          mode: "setup",
          remote: false,
          schema: workspace,
        });
        await setup.run(runner);
        await this.surface.complete(generation);
        this.options.progress?.("setup");
        await this.unbind();
      }
      await this.surface.finalizePrepare(targetSchema, generation);
      this.options.progress?.("finalizePrepare");
      await this.bind(targetSchema, generation);
      await this.advance("materialize", () => this.surface.materialize(generation));
      await this.surface.validate(targetSchema, generation);
      this.options.progress?.("validate");
      await this.unbind();
      await this.surface.finalize(targetSchema, generation);
      this.options.progress?.("cutover");
      this.deleted.add(prepared.activeGeneration);
    } finally {
      if (this.bound) await this.surface.unbind().catch(() => undefined);
    }
  }

  /** Deletes every replaced generation; a failed delete waits for the next open. */
  async sweep(): Promise<void> {
    for (const generation of this.deleted) {
      await this.advance("delete", () => this.surface.delete(generation)).catch(() => undefined);
    }
  }

  private async bind(schema: StoreSchema, generation: number): Promise<void> {
    await this.surface.bind(schema, generation);
    this.bound = true;
  }

  private async unbind(): Promise<void> {
    await this.surface.unbind();
    this.bound = false;
  }

  /** Repeats one bounded step until the surface reports it `done`. */
  private async advance(phase: CandidatePhase, step: () => Promise<CandidateStep>): Promise<void> {
    for (;;) {
      const result = await step();
      this.options.progress?.(phase);
      if (result.done) return;
    }
  }
}

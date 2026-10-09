import type { JobCompletion, ScheduledJob } from "../storage/types";
import type { Journal } from "./journal";

/**
 * What a mutation defers to its outermost commit: the jobs and cancels the commit carries, the
 * effects that run once it lands, and the upload URLs its push counts. A nested mutation adds to its
 * root's, and its savepoint rewinds them with its writes, as Convex rolls back a sub-transaction's
 * scheduled functions.
 */
export class Effects {
  readonly schedules: ScheduledJob[] = [];
  readonly cancels: JobCompletion[] = [];
  readonly scheduled: string[] = [];
  readonly uploads: string[] = [];
  readonly committed: Array<() => Promise<void>> = [];

  constructor(private readonly journal: Journal) {}

  /** A job the mutation schedules; `carried` when its commit writes the job's row. */
  schedule(job: ScheduledJob, carried: boolean): void {
    this.add(this.scheduled, job.jobId);
    if (carried) this.add(this.schedules, job);
  }

  cancel(completion: JobCompletion): void {
    this.add(this.cancels, completion);
  }

  upload(url: string): void {
    this.add(this.uploads, url);
  }

  /** Runs once the outermost commit lands. */
  after(effect: () => Promise<void>): void {
    this.add(this.committed, effect);
  }

  private add<T>(list: T[], item: T): void {
    list.push(item);
    this.journal.record(() => list.pop());
  }
}

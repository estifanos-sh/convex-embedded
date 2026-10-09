import type { JobCompletion, ScheduledJob } from "../storage/types";
import type { Journal } from "./journal";

/**
 * What a mutation defers to its outermost commit: the jobs, cancels and file deletes the commit
 * carries, the notifications that follow it, and the upload URLs its push counts. A nested mutation
 * adds to its root's, and its savepoint rewinds them with its writes, as Convex rolls back a
 * sub-transaction's scheduled functions.
 */
export class Effects {
  readonly schedules: ScheduledJob[] = [];
  readonly cancels: JobCompletion[] = [];
  /** The device's own ids of the files the mutation deletes. */
  readonly deletes = new Set<string>();
  readonly uploads: string[] = [];
  readonly committed: Array<() => void> = [];

  constructor(private readonly journal: Journal) {}

  schedule(job: ScheduledJob): void {
    this.add(this.schedules, job);
  }

  cancel(completion: JobCompletion): void {
    this.add(this.cancels, completion);
  }

  delete(storageId: string): void {
    this.deletes.add(storageId);
    this.journal.record(() => this.deletes.delete(storageId));
  }

  upload(url: string): void {
    this.add(this.uploads, url);
  }

  /** Runs once the outermost commit lands: it tells what the commit changed, and changes nothing. */
  after(notify: () => void): void {
    this.add(this.committed, notify);
  }

  private add<T>(list: T[], item: T): void {
    list.push(item);
    this.journal.record(() => list.pop());
  }
}

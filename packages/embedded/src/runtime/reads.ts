import type { PagedRead, ReadReport } from "../storage/call";
import type { Lease } from "./objects";
import { ReadAuthority } from "./cache";
import type { InvalidationKey } from "./core";

export type Paged = PagedRead;

/**
 * What one run of a watched query read, as the core reported it: the tables and rows it read, the
 * collaborative fields it disclosed, its paginated reads, and what only the deployment's copy
 * could have answered. The core matches commits against it; the host reads it to decide what a
 * watch may answer.
 */
export class Reads {
  readonly whole = new Set<InvalidationKey>();
  readonly docs = new Map<InvalidationKey, Set<string>>();
  /** The collaborative fields of each table the evaluation read. */
  readonly disclosed = new Map<InvalidationKey, Set<string>>();
  /** The tables a scan or a window read. */
  private readonly scanned = new Set<InvalidationKey>();
  authority: ReadAuthority | undefined;
  /** The paginated reads the evaluation made, in order. */
  readonly pages: Paged[] = [];
  /** The pages whose pinned end a paginated read of the evaluation started at. */
  readonly anchors = new Set<string>();
  /** Whether the evaluation read a hosted file whose bytes the device does not hold yet. */
  waiting = false;
  /** What holds the local URLs the evaluation was handed (`Objects.open`). */
  readonly lease: Lease | undefined;

  constructor(lease?: Lease) {
    this.lease = lease;
  }

  static from(report: ReadReport, lease?: Lease, authority?: ReadAuthority): Reads {
    const reads = new Reads(lease);
    const { set } = report;
    for (const table of set.whole) reads.whole.add(table);
    for (const { table, ids } of set.docs) reads.docs.set(table, new Set(ids));
    for (const { table, fields } of set.disclosed) reads.disclosed.set(table, new Set(fields));
    for (const { table } of set.points) reads.scanned.add(table);
    for (const { table } of set.windows) reads.scanned.add(table);
    reads.pages.push(...report.pages);
    for (const page of report.anchors) reads.anchors.add(page);
    reads.waiting = report.waiting;
    if (authority !== undefined) {
      authority.foreign = report.foreign;
      for (const miss of report.misses) authority.misses.add(miss);
      reads.authority = authority;
    }
    return reads;
  }

  get tables(): Set<InvalidationKey> {
    return new Set([...this.whole, ...this.docs.keys(), ...this.scanned]);
  }
}

import type { RunWrite } from "../storage/call";
import type { RunSurface, StoredDoc, TableDef } from "../storage/types";
import type { Meter } from "../runtime/meter";

const NOTHING = new Uint8Array(0);

/**
 * The handler's side of a mutation's run, the handler port (`crates/storage/src/store/run.rs`):
 * each read answered by the run from what it staged over the store, each write encoded once by its
 * caller and handed to the run, which checks, measures, refuses or stages it. The transaction's
 * meter charges what the run counts: a write the meter would refuse never lands, since the run
 * stages nothing past the room the meter leaves. The QuickJS context shim (lane Q0b) succeeds it.
 */
export class Shim {
  constructor(
    private readonly run: RunSurface,
    private readonly meter: Meter,
  ) {}

  /** The row `id` of `def` as the handler reads it, charged as a read; `tracked` for its push. */
  read(def: TableDef, id: string, tracked: boolean): StoredDoc | undefined {
    const read = this.run.read(def.name, id, tracked);
    if (read === undefined) return undefined;
    this.meter.found(def, read.size);
    return read.row;
  }

  /** Stages one insert, patch, replace or delete of `def`, charging the row it read and left. */
  write(def: TableDef, write: RunWrite, value: Uint8Array = NOTHING): void {
    const reads = write.kind !== "insert";
    this.meter.reserve({ documentsWritten: 1, ...(reads ? { documentsRead: 1 } : {}) });
    const written = this.run.write(write, this.meter.room(), value);
    if (reads) this.meter.found(def, written.read);
    this.meter.write(written.written);
  }

  /**
   * Records `id` as the alias of hosted id `convexId` of `table`, as a pull records one for a row
   * the device does not hold yet: the row adopts it when it arrives, and a push binds it.
   */
  alias(table: string, id: string, convexId: string): void {
    this.run.write({ kind: "alias", table, id, convexId }, this.meter.room(), NOTHING);
  }

  /** A point the run can roll back to. */
  mark(): number {
    return this.run.mark();
  }

  rewind(mark: number): void {
    this.run.rewind(mark);
  }
}

import type { GenericDataModel } from "convex/server";
import { Shim } from "../device/shim";
import type { Core } from "./core";
import { Writer } from "./database";
import { Effects } from "./effects";
import { Journal } from "./journal";
import { Meter } from "./meter";
import { Overlay, type OverlaySource } from "./overlay";
import { Snapshot } from "./snapshot";
import { ROOT_INSTANCE, type RuntimeScope } from "./registry";

interface TransactionOptions {
  placement: "replicated" | "local";
}

/** A point a nested call rolls back to: the transaction's journal's and its run's. */
export interface Mark {
  readonly journal: number;
  readonly run: number;
}

/**
 * One mutation's run across every scope it touched: the rows it stages live in the store's run
 * (`store.run`), which commits them as one; this keeps what the handler's side owns, its meter,
 * snapshot, deferred effects, and each table's overlay its queries read the staged rows through.
 */
export class Transaction {
  private readonly writers = new Map<string, Writer<GenericDataModel>>();
  private readonly overlays = new Map<string, Overlay>();
  private readonly journal = new Journal();
  readonly effects = new Effects(this.journal);
  /** What the whole transaction reads, writes and schedules, across every scope and nested call. */
  readonly meter: Meter;
  /** The snapshot the transaction reads at, across every scope and nested call. */
  readonly snapshot: Snapshot;
  readonly shim: Shim;
  private readonly source: OverlaySource;

  constructor(
    private readonly core: Pick<Core, "store" | "scope" | "registry">,
    private readonly options: TransactionOptions,
  ) {
    const { store } = core;
    this.meter = new Meter(store, this.journal);
    this.snapshot = new Snapshot(store.clock);
    this.shim = new Shim(store.run, this.meter);
    this.source = {
      row: (table, id) => store.run.read(table, id, false)?.row,
      bases: (table, ids) => store.doc.read(table, ids, [], false),
    };
  }

  writer(scope: RuntimeScope): Writer<GenericDataModel> {
    let existing = this.writers.get(scope.instancePath);
    if (!existing) {
      existing = new Writer<GenericDataModel>(
        this.core.store,
        scope.schema,
        this.core.registry.ids,
        this,
        scope.instancePath === ROOT_INSTANCE,
        this.options.placement === "local" ? "device" : "replicated",
        this.meter,
        this.effects,
      );
      this.writers.set(scope.instancePath, existing);
    }
    return existing;
  }

  /** The overlay of `table`'s staged rows its queries read. */
  overlay(table: string): Overlay {
    let overlay = this.overlays.get(table);
    if (!overlay)
      this.overlays.set(table, (overlay = new Overlay(table, this.source, this.journal)));
    return overlay;
  }

  /** A point a nested call can roll back to; marking copies nothing staged. */
  mark(): Mark {
    return { journal: this.journal.mark(), run: this.shim.mark() };
  }

  /** Undoes every staged change since `mark`, in every scope. */
  rewind(mark: Mark): void {
    this.shim.rewind(mark.run);
    this.journal.rewind(mark.journal);
    for (const overlay of this.overlays.values()) overlay.reset();
  }
}

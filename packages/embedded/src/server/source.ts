import type { FunctionArgs, GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import type { Doc } from "../component/server";
import type { Source } from "../component/chunked/source";
import type { Version } from "../component/chunked/version";
import type { Refused } from "../component/sequenced/answers";
import { Meter } from "../component/meter";
import type { Kind } from "../sequence/schema";
import type { Usage } from "../lib/limit";
import type { EmbeddedComponent } from "./define";
import {
  type Ask,
  type Checked,
  Folds,
  type Holds,
  type Place,
  type Seated,
  type Stored,
  type TrialArgs,
} from "./folds";
import type { Installation } from "./installation";
import { Settles, type Wake } from "./settles";

export class Installed implements Source {
  constructor(
    private readonly ctx: GenericMutationCtx<GenericDataModel>,
    private readonly installation: Installation,
  ) {}

  get now(): bigint {
    return this.ctx.meta.getSnapshotTs();
  }

  check(asking: Ask, stale?: boolean, rows?: readonly (Stored | undefined)[]): Promise<Checked>;
  check(
    asking: Ask,
    stale: boolean,
    rows: readonly (Stored | undefined)[] | undefined,
    reserve: Partial<Usage>,
  ): Promise<Checked | undefined>;
  async check(
    asking: Ask,
    stale?: boolean,
    rows?: readonly (Stored | undefined)[],
    reserve?: Partial<Usage>,
  ): Promise<Checked | undefined> {
    return reserve === undefined
      ? await Folds.check(this.ctx, this.installation, asking, stale, rows)
      : await Folds.check(this.ctx, this.installation, asking, stale ?? false, rows, reserve);
  }

  async bodies(
    field: string,
    incs: number[],
    version: Version,
  ): Promise<Doc<"chunkBodies">[] | null> {
    return await this.ctx.runQuery(
      Folds.FURTHER,
      { field, incs, version },
      { useStaleSnapshot: true },
    );
  }

  async kept(
    field: string,
    version: Version,
    seed: string | undefined,
  ): Promise<Uint8Array[] | undefined> {
    return await Folds.kept(this.ctx, this.installation, field, version, seed);
  }

  async stored(places: readonly Place[]): Promise<Stored[] | undefined> {
    return await Folds.stored(this.ctx, this.installation, places);
  }

  async hold(
    fields: readonly Holds[],
    marks: FunctionArgs<EmbeddedComponent["chunks"]["hold"]>["marks"],
    keep: { bytes: number; documents: number },
  ): Promise<{ held: ReadonlySet<string>; marked: boolean }> {
    return await Folds.hold(this.ctx, this.installation, fields, marks, keep);
  }

  async log(args: FunctionArgs<EmbeddedComponent["chunks"]["log"]>): Promise<void> {
    await this.ctx.runMutation(this.installation.component.chunks.log, args);
  }

  async trial(fields: readonly Holds[]): Promise<TrialArgs | undefined> {
    return await Folds.trial(this.ctx, this.installation, fields);
  }

  async try(args: TrialArgs): Promise<{ held: boolean; refused?: Refused }> {
    return await Folds.try(this.ctx, this.installation, args);
  }

  async unseat(place: Place, seat: Seated): Promise<void> {
    await Folds.unseat(this.ctx, place, seat);
  }

  async wake(wakes: readonly Wake[]): Promise<GenericId<"_scheduled_functions"> | undefined> {
    return await new Settles(this.ctx.scheduler).rows(wakes);
  }

  async refuse(error: unknown): Promise<Error | undefined> {
    return await new Meter(this.ctx).refuse(error);
  }

  kind(table: string, name: string): Kind | undefined {
    return this.installation.kinds.get(table)?.get(name);
  }
}

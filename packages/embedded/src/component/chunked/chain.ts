/**
 * The owner chain's exit (hybrid.md §3, build2.md §6): a wake or a link decides from a stale read
 * whether a live job is certain to fold what it would, and exits without a transaction if so. A
 * job that folds always hands a link, so a job left live is one whose transaction has not
 * committed, and every row past the cursor has a live job that will reach it: the push's wake, or
 * the owner's link. A fold that found nothing writes nothing, and hands nothing, since every later
 * row's own wake then finds no live owner.
 */
import type { Driving } from "./answer";
import type { Exit } from "../../../../../docs/spec/fields/log.yaml";

export type Decision =
  | { readonly kind: "fold" }
  | { readonly kind: "behind" }
  | { readonly kind: "exit"; readonly why: "idle" | "owner" | "wake" | "wedged" };

/** {@link Exit}. `live`: whether a job id names a scheduled function not yet finished, read on
 * the same snapshot. The owner trusts a snapshot at or past its bound, and any other job one that
 * holds its own scheduled function, so at or past the commit that scheduled it and logged its
 * rows; an older read is `behind`, and the job reads the same documents again in its transaction,
 * where it trusts them, and decides there. `code`: this deployment's wedge digest pair. */
export class Chain {
  constructor(private readonly code: { readonly code: string; readonly digest: string }) {}

  decide(driving: Driving, job: string, live: (id: string) => boolean): Decision {
    const control = driving.control;
    const owns = control?.job === job;
    const trusted =
      owns && control?.bound !== undefined ? driving.snapshot >= control.bound : live(job);
    if (!trusted) return { kind: "behind" };
    const oldest = driving.oldest;
    if (oldest === undefined) return { kind: "exit", why: "idle" };
    const wedge = control?.wedge;
    if (wedge !== undefined && wedge.code === this.code.code && wedge.digest === this.code.digest)
      return { kind: "exit", why: "wedged" };
    if (owns && control?.bound !== undefined && oldest.ts > control.bound)
      return { kind: "exit", why: "owner" };
    if (
      !owns &&
      control?.job !== undefined &&
      control.bound !== undefined &&
      live(control.job) &&
      oldest.ts <= control.bound
    )
      return { kind: "exit", why: "owner" };
    if (!owns && oldest.wake !== undefined && oldest.wake !== job && live(oldest.wake))
      return { kind: "exit", why: "wake" };
    return { kind: "fold" };
  }
}

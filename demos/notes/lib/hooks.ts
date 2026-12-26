import { useMutation, useQuery } from "convex/react";
import { useEffect, useState, useSyncExternalStore } from "react";

import { state } from "../convex/_embedded/keys.ts";
import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import { decodeLock, type Lock } from "./devices.ts";
import type { Editor, Shown } from "./editor.ts";
import type { Failure } from "./failure.ts";
import {
  called,
  unexplained,
  unsavedContext,
  unsavedPage,
  unsavedTitle,
  why,
  type Unsaved,
} from "./refused.ts";
import type { Signal } from "./signal.ts";
import type { Status } from "./stance.ts";
import { Submission } from "./submission.ts";
import { gathered, type Named, type Together } from "./together.ts";
import type { Seated } from "./workspace.ts";

/** The signal's value, the component rendering again only when it is written. */
export function useSignal<T>(signal: Signal<T>): T {
  return useSyncExternalStore(signal.subscribe, signal.get, signal.get);
}

/**
 * The refusal of the body's writes, or `null`: its `save` alone, since every keystroke flips
 * whether a write is queued and a render of the body walks every block.
 */
export function useRefusal<B extends Shown>(body: Editor<B>): Failure | null {
  return useSyncExternalStore(body.save.subscribe, () => {
    const save = body.save.get();
    return save.kind === "failed" ? save.failure : null;
  });
}

/** This device's lock, as the screens that offer a sealed space read it. */
export function useLock(): Lock {
  return decodeLock(useQuery(state, {}));
}

/** What a "Not saved" row says, and its page once `rev:page` answers it readable. */
export function useUnsaved(unsaved: Unsaved) {
  const place = unsavedPage(unsaved);
  const page = useQuery(api.rev.page, place === undefined ? "skip" : { place });
  const refused = called(unsaved);
  return {
    page: page ?? undefined,
    title: unsavedTitle(unsaved),
    context: unsavedContext(unsaved, page),
    why: why(refused),
    code: unexplained(refused),
  };
}

/**
 * The join by the invite `token` (`spaces.join`): where it stands, and `run`, which hands `enter`
 * the space it answers.
 */
export function useJoin(
  token: string,
  decode: (error: unknown) => Failure,
  enter: (space: Id<"spaces">) => void,
) {
  const join = useMutation(api.spaces.join);
  const [submission] = useState(() => new Submission(decode));
  const joining = useSignal(submission.state);
  const run = async (): Promise<void> => {
    const joined = join({ token });
    if (await submission.run(joined)) enter(await joined);
  };
  return { joining, run };
}

/**
 * Seats the caller in a space `spaces:get` answers them unseated in, as it opens (`spaces.ts`,
 * `seat`), once this device's keys are unlocked: a locked one adds no member, and seats here when
 * another device approves it.
 */
export function useSeat(space: Seated | undefined, fail: (error: unknown) => void): void {
  const seat = useMutation(api.spaces.seat);
  const unlocked = useLock().kind === "unlocked";
  const unseated = unlocked && space?.seated === false ? space.space._id : undefined;
  useEffect(() => {
    if (unseated !== undefined) seat({ space: unseated }).catch(fail);
  }, [unseated, seat, fail]);
}

/**
 * Who edits `space` together with `me` while the deployment is out of reach, or `undefined` while
 * it is in reach or this device is linked to nobody in the space (`client.peers()`,
 * docs/spec/sync/peers.yaml, Observed). Each member is named by the app's own `members` row.
 */
export function useTogether(
  status: Status,
  space: Id<"spaces">,
  me: string | undefined,
): Together | undefined {
  const away = useSignal(status.away);
  const room = useSignal(status.peers)?.rooms.find((each) => each.audience === space);
  const members = useQuery(
    api.members.named,
    room === undefined ? "skip" : { space, users: room.members.map(({ user }) => user) },
  );
  if (!away || room === undefined || me === undefined) return undefined;
  return gathered(
    room,
    new Map((members ?? []).map((member: Named) => [member.user, member.name])),
    me,
  );
}

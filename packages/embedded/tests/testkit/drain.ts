import type { StoreBinding } from "../../src/storage/binding";

/**
 * Runs maintenance steps until nothing is left to fold or merge, folding the log however small:
 * the store an idle host's steps reach once its log is worth folding, for a test that needs it now.
 */
export async function drain(store: Pick<StoreBinding, "maintenance">): Promise<void> {
  for (;;) {
    const frames = Math.max(1, await store.maintenance.wake("idle"));
    const step = await store.maintenance.step(frames);
    if (step.frames === 0 && step.remaining === 0) return;
  }
}

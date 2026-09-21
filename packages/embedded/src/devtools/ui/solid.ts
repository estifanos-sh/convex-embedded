import { createSignal, onCleanup, type Accessor } from "solid-js";

import type { Signal } from "../../lib/signal";

/** The signal's value as a Solid accessor, tracked for as long as the owning root lives. */
export function accessor<T>(signal: Signal<T>): Accessor<T> {
  const [value, set] = createSignal(signal.get());
  onCleanup(signal.subscribe((next) => set(() => next)));
  return value;
}

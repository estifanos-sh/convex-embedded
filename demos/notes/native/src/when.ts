import { clock as wall } from "./client";
import { useSignal } from "../../lib/hooks";

/** A sentence's first word capitalised. */
export function opening(phrase: string): string {
  return phrase.charAt(0).toUpperCase() + phrase.slice(1);
}

/** The time a screen says "12 minutes ago" against, rendering again each minute. */
export function useNow(): number {
  return useSignal(wall.now);
}

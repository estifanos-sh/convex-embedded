import { useSyncExternalStore } from "react";

import { clock as wall } from "./client";

const weekday = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const short = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

/** A day as the history strip labels its ends: a weekday this week, else a short date. */
export function dayOf(at: number, now: number): string {
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  if (at >= midnight) return "Today";
  if (at >= midnight - 86_400_000) return "Yesterday";
  return at >= midnight - 6 * 86_400_000 ? weekday.format(at) : short.format(at);
}

/** A sentence's first word capitalised. */
export function opening(phrase: string): string {
  return phrase.charAt(0).toUpperCase() + phrase.slice(1);
}

/** The time a screen says "12 minutes ago" against, rendering again each minute. */
export function useNow(): number {
  return useSyncExternalStore(wall.now.subscribe, wall.now.get);
}

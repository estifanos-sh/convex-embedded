import { useSyncExternalStore } from "react";

import { clock as wall } from "./client";

const day = new Intl.DateTimeFormat(undefined, { month: "long", day: "numeric" });
const weekday = new Intl.DateTimeFormat(undefined, { weekday: "long" });
const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const short = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

/**
 * A time as a sentence says it: "now", "12 minutes ago", "3 hours ago", "yesterday at 18:20",
 * a weekday this week, then the date. Lower case, for the middle of a sentence.
 */
export function ago(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return minutes === 1 ? "1 minute ago" : `${minutes} minutes ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 12) return hours === 1 ? "1 hour ago" : `${hours} hours ago`;
  const midnight = new Date(now).setHours(0, 0, 0, 0);
  if (at >= midnight) return `today at ${clock.format(at)}`;
  if (at >= midnight - 86_400_000) return `yesterday at ${clock.format(at)}`;
  if (at >= midnight - 6 * 86_400_000) return weekday.format(at);
  return day.format(at);
}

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

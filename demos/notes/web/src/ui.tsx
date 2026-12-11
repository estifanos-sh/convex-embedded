import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";
import { ConvexError } from "convex/values";
import { ShieldCheck, TriangleAlert } from "lucide-react";
import { Component, type ReactElement, type ReactNode } from "react";

import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Empty as Blank,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty";
import { Spinner } from "@/components/ui/spinner";

/** What a failure shows: its typed code where it carries one, and its message. */
export type Failure = { readonly code: string | undefined; readonly message: string };

/** A submit: not run, running, or refused with its failure. */
export type Attempt =
  | { readonly kind: "idle" }
  | { readonly kind: "running" }
  | { readonly kind: "failed"; readonly failure: Failure };

/** A thrown value as its typed code and message: an `EmbeddedError`'s code, or a `ConvexError`'s. */
export function decodeFailure(error: unknown): Failure {
  if (error instanceof EmbeddedError) return { code: error.code, message: error.message };
  if (error instanceof ConvexError) {
    const data: unknown = error.data;
    const code =
      typeof data === "object" && data !== null && "code" in data && typeof data.code === "string"
        ? data.code
        : undefined;
    return { code, message: code === undefined ? error.message : sentence(code) };
  }
  return { code: undefined, message: error instanceof Error ? error.message : String(error) };
}

/** The demo's own refusal codes, said as the person would read them. */
function sentence(code: string): string {
  switch (code) {
    case "LOCKED":
      return "This page is locked.";
    case "FORBIDDEN":
      return "Your role in this space doesn't allow that.";
    case "NOT_FOUND":
      return "It's no longer here.";
    case "ALREADY_MEMBER":
      return "They're already a member.";
    case "LAST_OWNER":
      return "A space keeps at least one owner.";
    case "HOME":
      return "A space's home page can't be trashed.";
    case "INVALID_TAG":
      return "A tag is 1 to 32 characters.";
    case "INVALID_NAME":
      return "Type a name.";
    case "INVALID_CODE":
      return "That link couldn't be made. Try again.";
    default:
      return code.toLowerCase().replaceAll("_", " ");
  }
}

/** Whether a failure is the device waiting on a key it does not hold (sealed.yaml, Unkeyed). */
export function unheld(failure: Failure): boolean {
  return failure.code === "EMBEDDED_UNHELD";
}

/** A region's empty answer: one line, one line of help, one action at most. */
export function Empty(props: { title: string; body?: string; children?: ReactNode }): ReactElement {
  return (
    <Blank>
      <EmptyHeader>
        <EmptyTitle>{props.title}</EmptyTitle>
        {props.body === undefined ? null : <EmptyDescription>{props.body}</EmptyDescription>}
      </EmptyHeader>
      {props.children === undefined ? null : <EmptyContent>{props.children}</EmptyContent>}
    </Blank>
  );
}

/** A region whose answer has not landed: one small indicator, from the first frame. */
export function Loading(props: { label?: string }): ReactElement {
  return (
    <div className="flex justify-center p-6 text-muted-foreground" role="status">
      <Spinner aria-label={props.label ?? "Loading"} />
    </div>
  );
}

/** An inline failure: the typed message, and its one action where there is one. */
export function Banner(props: {
  failure: Failure;
  action?: { label: string; run: () => void };
}): ReactElement {
  return (
    <Alert variant="destructive" className="my-3">
      <TriangleAlert />
      <AlertDescription>{props.failure.message}</AlertDescription>
      {props.action === undefined ? null : (
        <AlertAction>
          <Button variant="outline" size="sm" onClick={props.action.run}>
            {props.action.label}
          </Button>
        </AlertAction>
      )}
    </Alert>
  );
}

/**
 * A sealed value this device cannot read yet: one line, never fake text (sealed.yaml,
 * Delivered). A forged one is the same line in the refused colour.
 */
export function SealedRow(props: { failure: Failure; locked: boolean }): ReactElement {
  const forged = props.failure.code === "EMBEDDED_SEALED";
  return (
    <Alert variant={forged ? "destructive" : "default"}>
      {forged ? <TriangleAlert /> : <ShieldCheck />}
      <AlertDescription>
        {forged
          ? "This was changed by someone outside the space, so it isn't shown."
          : props.locked
            ? "Sealed. Add this browser from a device that has your notes to read it."
            : "Sealed. It opens here once its key arrives."}
      </AlertDescription>
    </Alert>
  );
}

type RegionState = { failure: Failure | null; attempt: number };

/**
 * One region of the screen whose queries may throw, as Convex's hooks throw a query's error: the
 * region shows the failure in place, and the rest of the screen keeps working.
 */
export class Region extends Component<
  { children: ReactNode; fallback?: (failure: Failure, retry: () => void) => ReactNode },
  RegionState
> {
  state: RegionState = { failure: null, attempt: 0 };

  static getDerivedStateFromError(error: unknown): Partial<RegionState> {
    return { failure: decodeFailure(error) };
  }

  readonly retry = (): void => {
    this.setState((state) => ({ failure: null, attempt: state.attempt + 1 }));
  };

  render(): ReactNode {
    const { failure, attempt } = this.state;
    if (failure === null) return <Keyed key={attempt}>{this.props.children}</Keyed>;
    if (this.props.fallback !== undefined) return this.props.fallback(failure, this.retry);
    return <Banner failure={failure} action={{ label: "Retry", run: this.retry }} />;
  }
}

function Keyed(props: { children: ReactNode }): ReactNode {
  return props.children;
}

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
const absolute = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

/** `at` as the person reads it beside `now`: "now" under a minute, "2 minutes ago", "yesterday". */
export function ago(at: number, now: number): string {
  if (now - at < 60_000) return relative.format(0, "second");
  const seconds = Math.round((at - now) / 1000);
  const steps: [Intl.RelativeTimeFormatUnit, number][] = [
    ["second", 60],
    ["minute", 60],
    ["hour", 24],
    ["day", 7],
    ["week", 4.35],
    ["month", 12],
    ["year", Infinity],
  ];
  let value = seconds;
  for (const [unit, size] of steps) {
    if (Math.abs(value) < size) return relative.format(Math.round(value), unit);
    value /= size;
  }
  return relative.format(Math.round(value), "year");
}

const day = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" });

/** `at` as a list's right edge shows it: "now", "5m", "3h", "2d", then the date. */
export function brief(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 24 * 60) return `${Math.floor(minutes / 60)}h`;
  if (minutes < 7 * 24 * 60) return `${Math.floor(minutes / (24 * 60))}d`;
  return day.format(at);
}

/** `at` in full, as a hover shows it. */
export function when(at: number): string {
  return absolute.format(at);
}

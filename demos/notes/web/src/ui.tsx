import { ShieldCheck, TriangleAlert } from "lucide-react";
import type { PaginationStatus } from "convex/react";
import {
  Component,
  useEffect,
  useEffectEvent,
  useRef,
  type ReactElement,
  type ReactNode,
} from "react";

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

import { said, type Failure } from "../../lib/failure";
import { failures } from "./lib/client";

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

/**
 * What stands after a paginated list: a mark that reads the next page once it scrolls into view,
 * and the indicator while that page loads.
 */
export function More(props: { status: PaginationStatus; onMore: () => void }): ReactElement | null {
  const { status } = props;
  const mark = useRef<HTMLDivElement>(null);
  const onMore = useEffectEvent(props.onMore);
  useEffect(() => {
    const node = mark.current;
    if (node === null || status !== "CanLoadMore") return;
    const seen = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) onMore();
    });
    seen.observe(node);
    return () => seen.disconnect();
  }, [status]);
  if (status === "LoadingMore") return <Loading />;
  if (status !== "CanLoadMore") return null;
  return <div ref={mark} aria-hidden className="h-px" />;
}

/** An inline failure: the typed message, and its one action where there is one. */
export function Banner(props: {
  failure: Failure;
  action?: { label: string; run: () => void };
}): ReactElement {
  return (
    <Alert variant="destructive" className="my-3">
      <TriangleAlert />
      <AlertDescription>
        {said(props.failure)}
        {props.failure.kind === "unsaid" ? <Details code={props.failure.code} /> : null}
      </AlertDescription>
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

/** An unsaid failure's typed code, behind a disclosure. */
export function Details(props: { code: string | undefined }): ReactElement {
  return (
    <details className="text-xs text-muted-foreground">
      <summary className="cursor-default">Details</summary>
      <code className="font-mono">{props.code ?? "No code"}</code>
    </details>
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
            ? "Sealed. Add this browser from a device that opens your sealed spaces to read it."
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
    return { failure: failures.decode(error) };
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

const absolute = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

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

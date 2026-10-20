import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";
import { Component, useState, type ReactElement } from "react";

import { client } from "./lib/client";

type FatalFailure = { message: string; code: string | undefined };

let failure: FatalFailure | null = null;
const listeners = new Set<() => void>();
const pageTeardownMessage = "ConvexEmbeddedClient worker was terminated during page teardown.";
const artifactContractMismatch = /storage artifact (?:binding|wire) contract mismatch at /i;

export function startupFailureGuidance(message: string): string | null {
  return artifactContractMismatch.test(message)
    ? "Rebuild the browser WASM storage artifact, restart the development build if needed, then reload this page. Deleting local data will not update stale code."
    : null;
}

export function isPageTeardownFailure(error: unknown): boolean {
  return error instanceof Error && error.message === pageTeardownMessage;
}

export function reportStartupFailure(error: unknown): void {
  const next = fatalFailure(error);
  if (failure?.message === next.message) return;
  failure = next;
  for (const listener of listeners) listener();
}

type DemoErrorBoundaryState = { failure: FatalFailure | null };

export class DemoErrorBoundary extends Component<
  { children: ReactElement },
  DemoErrorBoundaryState
> {
  state: DemoErrorBoundaryState = { failure };

  static getDerivedStateFromError(error: unknown): DemoErrorBoundaryState {
    return { failure: fatalFailure(error) };
  }

  componentDidMount(): void {
    listeners.add(this.onFailure);
  }

  componentDidCatch(error: unknown): void {
    reportStartupFailure(error);
  }

  componentWillUnmount(): void {
    listeners.delete(this.onFailure);
  }

  render(): ReactElement | null {
    if (this.state.failure !== null) return <FatalStartupError {...this.state.failure} />;
    return this.props.children;
  }

  private readonly onFailure = (): void => {
    this.setState({ failure });
  };
}

function fatalFailure(error: unknown): FatalFailure {
  return {
    message: error instanceof Error ? error.message : String(error),
    code: error instanceof EmbeddedError ? error.code : undefined,
  };
}

function FatalStartupError(props: FatalFailure): ReactElement {
  if (props.code === "EMBEDDED_STORE_INCOMPATIBLE") return <OlderStoreNotice />;
  const guidance = startupFailureGuidance(props.message);
  return (
    <main className="fatalStartupError" role="alert">
      <h1>Convex Embedded could not start</h1>
      {guidance === null ? null : <p>{guidance}</p>}
      <p>{props.message}</p>
    </main>
  );
}

function OlderStoreNotice(): ReactElement {
  const [confirming, setConfirming] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const reset = async () => {
    setResetting(true);
    try {
      await client.reset();
      location.reload();
    } catch (error) {
      setFailure(error instanceof Error ? error.message : String(error));
      setResetting(false);
    }
  };
  return (
    <main className="fatalStartupError" role="alert">
      <h1>This local data is from an older version and can't be opened.</h1>
      {confirming ? (
        <>
          <p>
            It may hold changes that never synced. They can't be recovered across this version
            change: resetting deletes them from this device for good.
          </p>
          <button type="button" disabled={resetting} onClick={() => void reset()}>
            {resetting ? "Resetting…" : "Delete local data and reset"}
          </button>
          <button type="button" disabled={resetting} onClick={() => setConfirming(false)}>
            Cancel
          </button>
        </>
      ) : (
        <button type="button" onClick={() => setConfirming(true)}>
          Reset local data
        </button>
      )}
      {failure === null ? null : <p>{failure}</p>}
    </main>
  );
}

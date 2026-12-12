import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";
import { Component, useState, type ReactElement } from "react";

import { client } from "./lib/client";
import { Details } from "./ui";

type FatalFailure = { message: string; code: string | undefined };

const artifactContractMismatch = /storage artifact (?:binding|wire) contract mismatch at /i;

export function startupFailureGuidance(message: string): string | null {
  return artifactContractMismatch.test(message)
    ? "Rebuild the browser WASM storage artifact, restart the development build if needed, then reload this page. Deleting local data will not update stale code."
    : null;
}

type DemoErrorBoundaryState = { failure: FatalFailure | null };

export class DemoErrorBoundary extends Component<
  { children: ReactElement },
  DemoErrorBoundaryState
> {
  state: DemoErrorBoundaryState = { failure: null };

  static getDerivedStateFromError(error: unknown): DemoErrorBoundaryState {
    return { failure: fatalFailure(error) };
  }

  render(): ReactElement | null {
    if (this.state.failure !== null) return <FatalStartupError {...this.state.failure} />;
    return this.props.children;
  }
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
      <h1>This couldn’t start</h1>
      <p>Reload the page to try again.</p>
      {guidance === null ? null : <p>{guidance}</p>}
      <Details code={props.code} />
    </main>
  );
}

function OlderStoreNotice(): ReactElement {
  const [step, setStep] = useState<
    | { kind: "idle" }
    | { kind: "confirm" }
    | { kind: "running" }
    | { kind: "failed"; code: string | undefined }
  >({ kind: "idle" });
  const reset = async () => {
    setStep({ kind: "running" });
    try {
      await client.reset();
      location.reload();
    } catch (error) {
      setStep({ kind: "failed", code: error instanceof EmbeddedError ? error.code : undefined });
    }
  };
  const resetting = step.kind === "running";
  return (
    <main className="fatalStartupError" role="alert">
      <h1>This local data is from an older version and can't be opened.</h1>
      {step.kind !== "idle" ? (
        <>
          <p>
            It may hold changes that never synced. They can't be recovered across this version
            change: resetting deletes them from this device for good.
          </p>
          <button type="button" disabled={resetting} onClick={() => void reset()}>
            {resetting ? "Resetting…" : "Delete local data and reset"}
          </button>
          <button type="button" disabled={resetting} onClick={() => setStep({ kind: "idle" })}>
            Cancel
          </button>
        </>
      ) : (
        <button type="button" onClick={() => setStep({ kind: "confirm" })}>
          Reset local data
        </button>
      )}
      {step.kind === "failed" ? (
        <>
          <p>The reset didn’t work. Reload the page to try again.</p>
          <Details code={step.code} />
        </>
      ) : null}
    </main>
  );
}

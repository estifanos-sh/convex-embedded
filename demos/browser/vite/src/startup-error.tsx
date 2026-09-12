import { Component, type ReactElement } from "react";

type FatalFailure = { message: string };

let failure: FatalFailure | null = null;
const listeners = new Set<() => void>();
const pageTeardownMessage = "ConvexEmbeddedClient worker was terminated during page teardown.";

export function isPageTeardownFailure(error: unknown): boolean {
  return error instanceof Error && error.message === pageTeardownMessage;
}

export function reportStartupFailure(error: unknown): void {
  const message = error instanceof Error ? error.message : String(error);
  if (failure?.message === message) return;
  failure = { message };
  for (const listener of listeners) listener();
}

type DemoErrorBoundaryState = { failure: FatalFailure | null };

export class DemoErrorBoundary extends Component<
  { children: ReactElement },
  DemoErrorBoundaryState
> {
  state: DemoErrorBoundaryState = { failure };

  static getDerivedStateFromError(error: unknown): DemoErrorBoundaryState {
    return { failure: { message: error instanceof Error ? error.message : String(error) } };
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
    if (this.state.failure !== null)
      return <FatalStartupError message={this.state.failure.message} />;
    return this.props.children;
  }

  private readonly onFailure = (): void => {
    this.setState({ failure });
  };
}

function FatalStartupError(props: FatalFailure): ReactElement {
  return (
    <main className="fatalStartupError" role="alert">
      <h1>Convex Embedded could not start</h1>
      <p>{props.message}</p>
    </main>
  );
}

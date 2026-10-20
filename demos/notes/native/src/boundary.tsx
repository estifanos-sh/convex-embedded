import { Component, type ReactNode } from "react";

type BoundaryState = { failed: false } | { failed: true; error: unknown };

/**
 * Shows `fallback` for the error a query threw into rendering, as Convex's `useQuery` throws one,
 * until `retry` renders the children again and their queries are read anew.
 */
export class QueryBoundary extends Component<
  { children: ReactNode; fallback: (error: unknown, retry: () => void) => ReactNode },
  BoundaryState
> {
  state: BoundaryState = { failed: false };

  static getDerivedStateFromError(error: unknown): BoundaryState {
    return { failed: true, error };
  }

  render(): ReactNode {
    return this.state.failed
      ? this.props.fallback(this.state.error, this.retry)
      : this.props.children;
  }

  private readonly retry = (): void => {
    this.setState({ failed: false });
  };
}

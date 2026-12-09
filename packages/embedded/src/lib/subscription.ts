type SubscriptionState = { kind: "subscribed"; stop: () => void } | { kind: "stopped" };

export class Subscription {
  private state: SubscriptionState;

  constructor(stop: () => void) {
    this.state = { kind: "subscribed", stop };
  }

  readonly stop = (): void => {
    if (this.state.kind !== "subscribed") return;
    const { stop } = this.state;
    this.state = { kind: "stopped" };
    stop();
  };
}

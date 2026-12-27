// docs/engineering/shape.yaml, Signal
export class Listeners<Heard extends unknown[]> {
  private readonly heard = new Set<(...heard: Heard) => void>();

  readonly on = (listener: (...heard: Heard) => void): (() => void) => {
    this.heard.add(listener);
    return () => void this.heard.delete(listener);
  };

  tell(...heard: Heard): void {
    for (const listener of this.heard) listener(...heard);
  }
}

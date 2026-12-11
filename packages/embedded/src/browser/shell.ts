import type { Registered } from "../../../../docs/spec/runtime/browser.yaml";
/** {@link Registered} */
interface Container {
  getRegistrations(): Promise<ReadonlyArray<Registration>>;
  register(url: string, options: { updateViaCache: "none" }): Promise<unknown>;
}

interface Registration {
  readonly active: { readonly scriptURL: string } | null;
  readonly installing: { readonly scriptURL: string } | null;
  readonly waiting: { readonly scriptURL: string } | null;
  unregister(): Promise<boolean>;
}

declare const navigator: { serviceWorker?: Container } | undefined;
declare const document: { baseURI: string } | undefined;

/** {@link Registered} */
export class Shell {
  static readonly FILE = "convex-embedded-sw.js";

  constructor(private readonly url: string | null) {}

  install(): void {
    const container = typeof navigator === "undefined" ? undefined : navigator.serviceWorker;
    if (container === undefined || typeof document === "undefined") return;
    if (this.url === null) {
      void this.release(container);
      return;
    }
    const script = new URL(this.url, document.baseURI).href;
    container.register(script, { updateViaCache: "none" }).catch(() => undefined);
  }

  private async release(container: Container): Promise<void> {
    const registrations = await container.getRegistrations().catch(() => []);
    for (const registration of registrations) {
      const worker = registration.active ?? registration.waiting ?? registration.installing;
      if (worker?.scriptURL.endsWith(`/${Shell.FILE}`)) await registration.unregister();
    }
  }
}

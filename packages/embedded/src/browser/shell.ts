/** The members of `navigator.serviceWorker` the shell reaches. */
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

/**
 * The app shell's service worker as the build named it: registered on every load, so the browser
 * checks it for a new build each time, and never served from the HTTP cache. Where the build
 * names none (a dev server), a worker an earlier build left on this origin is unregistered so it
 * never answers the dev server's modules.
 */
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

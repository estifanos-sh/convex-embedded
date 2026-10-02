import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { SignIn } from "../../../../app/lib/signin";

/**
 * Who the demo is signed in as. `name` is who the user said they are; `accepted` is whether the
 * deployment has accepted the token for it, which a device learns once it reaches the deployment
 * and keeps while offline.
 */
export type SessionState = { readonly name: string | null; readonly accepted: boolean };

const STORAGE_KEY = "convex-embedded-demo:name";

/** The demo's sign-in, kept across reloads so a signed-in device stays signed in offline. */
export class Session {
  #state: SessionState = { name: null, accepted: false };
  readonly #listeners = new Set<() => void>();
  readonly #client: ConvexEmbeddedClient;

  constructor(client: ConvexEmbeddedClient) {
    this.#client = client;
  }

  get state(): SessionState {
    return this.#state;
  }

  /** Signs in again as the name this browser last signed in with, if any. */
  open(): void {
    const name = stored();
    if (name !== null) this.signIn(name);
  }

  signIn(name: string): void {
    const trimmed = name.trim();
    if (trimmed === "") return;
    const signIn = new SignIn(trimmed);
    store(trimmed);
    this.#write({ name: trimmed, accepted: false });
    this.#client.auth.set(
      async () => await signIn.token(Date.now()),
      (accepted) => {
        if (this.#state.name === trimmed) this.#write({ name: trimmed, accepted });
      },
    );
  }

  signOut(): void {
    store(null);
    this.#write({ name: null, accepted: false });
    this.#client.auth.clear();
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  #write(state: SessionState): void {
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}

function stored(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

function store(name: string | null): void {
  try {
    if (name === null) localStorage.removeItem(STORAGE_KEY);
    else localStorage.setItem(STORAGE_KEY, name);
  } catch {}
}

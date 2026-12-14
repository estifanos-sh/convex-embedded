import { Signal } from "../../lib/signal";

/**
 * Where sign-in stands, as the app's root reads Convex Auth (`app.tsx`): unread while the
 * provider reads the session this device holds; signed out with the passkey sign-in and Create
 * account, whether one is waiting for its passkey and why the last was refused; signed in as the user
 * `people.me` names, with the sign-out.
 */
export type AccountState =
  | { readonly kind: "unread" }
  | {
      readonly kind: "signedOut";
      readonly pending: boolean;
      readonly refused: string | null;
      readonly signIn: () => void;
      readonly create: (username: string) => void;
    }
  | {
      readonly kind: "signedIn";
      readonly user: string;
      readonly name: string;
      readonly signOut: () => void;
    };

/**
 * Who the demo is signed in as, for the screens, menus and drills outside the root: a passkey
 * sign-in and a sign-out run through the root's Convex Auth hooks, so a drill's sign-in is a tap's.
 */
export class Account {
  readonly state = new Signal<AccountState>({ kind: "unread" });

  signIn(): void {
    const now = this.state.get();
    if (now.kind === "signedOut") now.signIn();
  }

  create(username: string): void {
    const now = this.state.get();
    if (now.kind === "signedOut" && username.trim() !== "") now.create(username.trim());
  }

  signOut(): void {
    const now = this.state.get();
    if (now.kind === "signedIn") now.signOut();
  }

  /** The signed-in user's name, `""` while nobody is. */
  get name(): string {
    const now = this.state.get();
    return now.kind === "signedIn" ? now.name : "";
  }
}

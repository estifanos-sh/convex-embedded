import type { ReactElement } from "react";

import { principal } from "~convex/lib/access";

import { Devices } from "./keys";
import { session } from "./lib/client";
import { Person } from "./mark";
import { Region } from "./ui";

/** Settings: who is signed in on this browser, and the account's devices. */
export function Settings(props: { name: string }): ReactElement {
  return (
    <div className="grouped">
      <h1 className="largeTitle">Settings</h1>
      <section>
        <header className="groupHeader">
          <h2>Account</h2>
        </header>
        <div className="group">
          <div className="row">
            <Person user={principal(props.name)} name={props.name} size={32} />
            <span className="rowText">
              <span className="rowName">{props.name}</span>
              <span className="rowSub">Signed in on this browser</span>
            </span>
            <button className="button quiet small" type="button" onClick={() => session.signOut()}>
              Sign out
            </button>
          </div>
        </div>
        <p className="footnote groupFoot">
          Signing in with the same name on another device lets you add it below.
        </p>
      </section>
      <Region>
        <Devices name={props.name} />
      </Region>
    </div>
  );
}

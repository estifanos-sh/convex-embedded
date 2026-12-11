import type { ReactElement } from "react";

import { principal } from "~convex/lib/access";

import { Icon } from "./icon";
import { Devices } from "./keys";
import { router, session } from "./lib/client";
import { Person } from "./mark";
import { phrase, sentences, useSync } from "./status";
import { Region } from "./ui";

/**
 * Settings, as the mobile apps group it: who is signed in and Sign out, where sync stands, the
 * account's devices, and Trash, every row on one left edge.
 */
export function Settings(props: { name: string }): ReactElement {
  const sync = useSync();
  const said = sentences(sync);
  return (
    <div className="grouped settings">
      <h1 className="largeTitle">Settings</h1>
      <section>
        <div className="group">
          <div className="row profile">
            <Person user={principal(props.name)} name={props.name} size={44} />
            <span className="rowText">
              <span className="rowName">{props.name}</span>
              <span className="rowSub">Signed in on this browser</span>
            </span>
          </div>
          <button className="row" type="button" onClick={() => session.signOut()}>
            <span className="rowName danger">Sign out</span>
          </button>
        </div>
      </section>
      <section>
        <div className="group">
          <div className="row">
            <span className="rowName">Sync</span>
            <span className="rowValue">{phrase(sync)}</span>
          </div>
          {sync.link === "stopped" && sync.message !== null ? (
            <div className="row">
              <span className="rowName">Stopped by</span>
              <span className="rowValue">{sync.message}</span>
            </div>
          ) : null}
        </div>
        {said === null ? null : <p className="footnote groupFoot">{said}</p>}
      </section>
      <Region>
        <Devices name={props.name} />
      </Region>
      <section>
        <div className="group">
          <button className="row" type="button" onClick={() => router.go({ kind: "trash" })}>
            <span className="rowName">Trash</span>
            <Icon name="disclosure" size={20} className="chevron" />
          </button>
        </div>
      </section>
    </div>
  );
}

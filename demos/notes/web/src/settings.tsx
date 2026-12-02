import { useState, type ReactElement } from "react";

import { Icon } from "./icon";
import { Devices } from "./keys";
import { session } from "./lib/client";
import { Avatar, Region } from "./ui";

type Section = "devices" | "account";

/** Settings: this device's account and the account's devices. */
export function Settings(props: { name: string }): ReactElement {
  const [section, setSection] = useState<Section>("devices");
  return (
    <div className="column wide settings">
      <h1 className="screenTitle">Settings</h1>
      <div className="segments" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={section === "devices"}
          onClick={() => setSection("devices")}
        >
          <Icon name="devices" size={16} />
          Devices
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={section === "account"}
          onClick={() => setSection("account")}
        >
          <Icon name="account" size={16} />
          Account
        </button>
      </div>
      {section === "devices" ? (
        <Region>
          <Devices />
        </Region>
      ) : (
        <section className="settingsSection">
          <div className="card accountCard">
            <Avatar name={props.name} size={32} />
            <span className="listLabel">{props.name}</span>
            <button className="button" type="button" onClick={() => session.signOut()}>
              <Icon name="signOut" size={18} />
              Sign out
            </button>
          </div>
        </section>
      )}
    </div>
  );
}

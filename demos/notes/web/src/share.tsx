import { Dialog } from "@base-ui/react/dialog";
import { Menu } from "@base-ui/react/menu";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Doc, Id } from "~convex/_generated/dataModel";
import { principal } from "~convex/lib/access";
import { state } from "~convex/_embedded/keys";

import { title } from "../../lib/workspace";
import { Icon } from "./icon";
import { Verify } from "./keys";
import { Avatar, Banner, decodeFailure, Loading, Region, type Failure } from "./ui";

type Role = Doc<"members">["role"];

const ROLES: readonly { role: Role; label: string; body: string }[] = [
  { role: "owner", label: "Owner", body: "Manages members" },
  { role: "editor", label: "Editor", body: "Writes pages" },
  { role: "viewer", label: "Viewer", body: "Reads pages" },
];

function label(role: Role): string {
  return ROLES.find((each) => each.role === role)?.label ?? role;
}

/**
 * Sharing a space: invite by name with a role, and each member with their role. A private
 * space's member is also verified in person, which pins their account on this device so a key
 * changed behind them is caught (docs/spec/sync/keys.yaml, Trusted).
 */
export function ShareDialog(props: {
  space: Id<"spaces"> | null;
  me: string;
  onClose: () => void;
}): ReactElement {
  return (
    <Dialog.Root
      open={props.space !== null}
      onOpenChange={(open) => (open ? undefined : props.onClose())}
    >
      <Dialog.Portal>
        <Dialog.Backdrop className="backdrop" />
        <Dialog.Popup className="dialog share">
          {props.space === null ? null : (
            <Region>
              <Body space={props.space} me={props.me} />
            </Region>
          )}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Body(props: { space: Id<"spaces">; me: string }): ReactElement {
  const space = useQuery(api.spaces.get, { id: props.space });
  const members = usePaginatedQuery(
    api.members.list,
    { space: props.space },
    { initialNumItems: 64 },
  );
  const keys = useQuery(state, {});
  const invite = useMutation(api.members.create);
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("editor");
  const [verifying, setVerifying] = useState<string | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const report = (error: unknown): void => setFailure(decodeFailure(error));
  if (space === undefined) return <Loading />;
  const sealed = space.space.kind === "private";
  const mine = members.results.find((member) => member.user === principal(props.me));
  const owner = mine?.role === "owner";
  const unverified = new Set(keys?.unverified ?? []);
  const send = (event: FormEvent): void => {
    event.preventDefault();
    const shown = name.trim();
    if (shown === "") return;
    setFailure(null);
    invite({ space: props.space, name: shown, role }).then(() => setName(""), report);
  };
  if (verifying !== null)
    return (
      <>
        <header className="dialogHeader">
          <button
            className="iconButton"
            type="button"
            aria-label="Back"
            onClick={() => setVerifying(null)}
          >
            <Icon name="back" size={18} />
          </button>
          <Dialog.Title className="dialogTitle">Verify {verifying}</Dialog.Title>
        </header>
        <Verify name={verifying} />
      </>
    );
  return (
    <>
      <header className="dialogHeader">
        <Dialog.Title className="dialogTitle">
          {sealed ? <Icon name="locked" size={20} className="sealedGlyph" /> : null}
          Share{" "}
          {space.space.home === undefined ? "this space" : <HomeTitle id={space.space.home} />}
        </Dialog.Title>
        <Dialog.Close className="iconButton" aria-label="Close">
          <Icon name="close" size={18} />
        </Dialog.Close>
      </header>
      {sealed ? (
        <p className="footnote">
          Members' devices hold this space's keys. Verify a member in person to be sure their
          devices are theirs.
        </p>
      ) : null}
      {owner ? (
        <form className="invite" onSubmit={send}>
          <input
            className="input"
            aria-label="Name to invite"
            placeholder="Invite by name"
            value={name}
            onChange={(event) => setName(event.currentTarget.value)}
          />
          <RoleMenu role={role} onChange={setRole} />
          <button className="button primary" type="submit" disabled={name.trim() === ""}>
            Invite
          </button>
        </form>
      ) : null}
      {failure === null ? null : <Banner failure={failure} />}
      {members.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <ul className="list members">
          {members.results.map((member) => (
            <Member
              key={member._id}
              member={member}
              me={member._id === mine?._id}
              owner={owner}
              sealed={sealed}
              unverified={unverified.has(member.user)}
              onVerify={() => setVerifying(member.name)}
              onFailure={report}
            />
          ))}
        </ul>
      )}
    </>
  );
}

function Member(props: {
  member: Doc<"members">;
  me: boolean;
  owner: boolean;
  sealed: boolean;
  unverified: boolean;
  onVerify: () => void;
  onFailure: (error: unknown) => void;
}): ReactElement {
  const { member } = props;
  const update = useMutation(api.members.update);
  const remove = useMutation(api.members.remove);
  return (
    <li className="listRow">
      <Avatar name={member.name} size={32} />
      <span className="listLabel">
        {member.name}
        {props.me ? <span className="muted"> (you)</span> : null}
      </span>
      {props.sealed && !props.me ? (
        props.unverified ? (
          <span className="badge" data-tone="refused">
            <Icon name="refused" size={16} />
            Key changed
          </span>
        ) : null
      ) : null}
      {props.sealed && !props.me ? (
        <button className="button quiet small" type="button" onClick={props.onVerify}>
          <Icon name="verified" size={16} />
          Verify
        </button>
      ) : null}
      {props.owner ? (
        <Menu.Root>
          <Menu.Trigger className="button quiet small">
            {label(member.role)}
            <Icon name="expand" size={16} />
          </Menu.Trigger>
          <Menu.Portal>
            <Menu.Positioner className="positioner" side="bottom" align="end" sideOffset={4}>
              <Menu.Popup className="popup menu">
                {ROLES.map((each) => (
                  <Menu.Item
                    key={each.role}
                    className="menuItem"
                    onClick={() =>
                      update({ id: member._id, role: each.role }).catch(props.onFailure)
                    }
                  >
                    <Icon
                      name="check"
                      size={18}
                      className={each.role === member.role ? undefined : "hidden"}
                    />
                    <span className="menuText">
                      {each.label}
                      <small>{each.body}</small>
                    </span>
                  </Menu.Item>
                ))}
                <Menu.Separator className="menuSeparator" />
                <Menu.Item
                  className="menuItem danger"
                  onClick={() => remove({ id: member._id }).catch(props.onFailure)}
                >
                  Remove from space
                </Menu.Item>
              </Menu.Popup>
            </Menu.Positioner>
          </Menu.Portal>
        </Menu.Root>
      ) : (
        <span className="muted">{label(member.role)}</span>
      )}
    </li>
  );
}

function RoleMenu(props: { role: Role; onChange: (role: Role) => void }): ReactElement {
  return (
    <Menu.Root>
      <Menu.Trigger className="button" type="button">
        {label(props.role)}
        <Icon name="expand" size={16} />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="positioner" side="bottom" align="end" sideOffset={4}>
          <Menu.Popup className="popup menu">
            {ROLES.map((each) => (
              <Menu.Item
                key={each.role}
                className="menuItem"
                onClick={() => props.onChange(each.role)}
              >
                <Icon
                  name="check"
                  size={18}
                  className={each.role === props.role ? undefined : "hidden"}
                />
                <span className="menuText">
                  {each.label}
                  <small>{each.body}</small>
                </span>
              </Menu.Item>
            ))}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}

/** A space's name: its home page's title. */
function HomeTitle(props: { id: Id<"pages"> }): ReactElement {
  const answer = useQuery(api.pages.get, { id: props.id });
  return <>{answer === undefined || answer === null ? "" : title(answer.page) || "this space"}</>;
}

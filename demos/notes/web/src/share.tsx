import { Dialog } from "@base-ui/react/dialog";
import { Menu } from "@base-ui/react/menu";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Doc, Id } from "~convex/_generated/dataModel";
import { principal } from "~convex/lib/access";
import { invite as mint, state } from "~convex/_embedded/keys";

import { title } from "../../lib/workspace";
import { Icon } from "./icon";
import { Verify } from "./keys";
import { Person } from "./mark";
import { Banner, decodeFailure, Loading, Region, type Failure } from "./ui";

type Role = Doc<"members">["role"];

type Linked = Doc<"invites">["role"];

const ROLES: readonly { role: Role; label: string; body: string }[] = [
  { role: "owner", label: "Owner", body: "Writes pages and manages members" },
  { role: "editor", label: "Editor", body: "Writes pages" },
  { role: "viewer", label: "Viewer", body: "Reads pages" },
];

const LINKED: readonly { role: Linked; label: string; body: string }[] = ROLES.flatMap((each) =>
  each.role === "owner" ? [] : [{ ...each, role: each.role }],
);

function label(role: Role): string {
  return ROLES.find((each) => each.role === role)?.label ?? role;
}

/** Crockford's base32 alphabet, lowercase: a link's code reads aloud without 0/O or 1/l doubts. */
const ALPHABET = "0123456789abcdefghjkmnpqrstvwxyz";

/** A fresh link code: 80 random bits as four groups of four symbols, `7q4k-m2zx-...`. */
function draw(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(10));
  let bits = 0;
  let held = 0;
  let code = "";
  for (const byte of bytes) {
    held = (held << 8) | byte;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      code += ALPHABET[(held >> bits) & 31] ?? "";
      if (code.length % 5 === 4 && code.length < 19) code += "-";
    }
  }
  return code;
}

/** A refusal of an invite link as the person reads it. */
function refusal(error: unknown): Failure {
  const failure = decodeFailure(error);
  switch (failure.code) {
    case "EMBEDDED_PENDING":
      return { ...failure, message: "You're offline. Share a link once you're back online." };
    case "EMBEDDED_INVALID_ARGUMENT":
      return {
        ...failure,
        message:
          "This space has no keys of its own yet, so it can't take an invite link. Spaces you make with New space can.",
      };
    default:
      return failure;
  }
}

/**
 * Sharing a space: each member with their role, and an invite link. A link goes out through the
 * platform's share, its text in the fragment no server receives, and whoever opens it first
 * joins in the role it names (docs/spec/sync/keys.yaml, Invited). A private space's member is
 * also verified in person, which pins their account on this device so a key changed behind them
 * is caught (Trusted).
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
        <Dialog.Popup className="sheet share">
          {props.space === null ? null : (
            <Region>
              <Body space={props.space} me={props.me} onClose={props.onClose} />
            </Region>
          )}
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

function Body(props: { space: Id<"spaces">; me: string; onClose: () => void }): ReactElement {
  const space = useQuery(api.spaces.get, { id: props.space });
  const members = usePaginatedQuery(
    api.members.list,
    { space: props.space },
    { initialNumItems: 64 },
  );
  const keys = useQuery(state, {});
  const [verifying, setVerifying] = useState<string | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  const report = (error: unknown): void => setFailure(decodeFailure(error));
  if (space === undefined) return <Loading />;
  const sealed = space.space.kind === "private";
  const mine = members.results.find((member) => member.user === principal(props.me));
  const owner = mine?.role === "owner";
  const unverified = new Set(keys?.unverified ?? []);
  if (verifying !== null)
    return (
      <>
        <header className="sheetHead">
          <button className="plainButton" type="button" onClick={() => setVerifying(null)}>
            Back
          </button>
          <Dialog.Title className="sheetTitle">Verify {verifying}</Dialog.Title>
        </header>
        <Verify name={verifying} />
      </>
    );
  return (
    <>
      <header className="sheetHead">
        <Dialog.Title className="sheetTitle">
          {space.space.home === undefined ? (
            "Share this space"
          ) : (
            <HomeTitle id={space.space.home} />
          )}
        </Dialog.Title>
        <Dialog.Close className="plainButton strong">Done</Dialog.Close>
      </header>
      {failure === null ? null : <Banner failure={failure} />}
      <header className="groupHeader">
        <h2>Members</h2>
      </header>
      {members.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <ul className="group">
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
      <p className="footnote groupFoot">
        Editors write pages. Viewers read them.
        {sealed
          ? " This space is private: its pages open only on members' own devices. Verify a member in person to be sure their devices are theirs."
          : ""}
      </p>
      {owner ? <Links space={props.space} /> : null}
    </>
  );
}

/**
 * The invite section: a role, one button that hands a fresh link to the platform's share, and the
 * links nobody has joined by yet, each of which an owner turns off. The app's row is written
 * before the link is minted, in the same tap, so a link shared is never one the app cannot find;
 * a mint refused deletes it again.
 */
function Links(props: { space: Id<"spaces"> }): ReactElement {
  const open = usePaginatedQuery(api.invites.list, { space: props.space }, { initialNumItems: 16 });
  const create = useMutation(api.invites.create);
  const link = useMutation(api.invites.link);
  const remove = useMutation(api.invites.remove);
  const share = useMutation(mint);
  const [role, setRole] = useState<Linked>("editor");
  const [failure, setFailure] = useState<Failure | null>(null);
  const invite = (): void => {
    setFailure(null);
    const code = draw();
    const report = (error: unknown): void => setFailure(refusal(error));
    const made = create({ space: props.space, code, role });
    share({ audience: props.space, url: `${location.origin}/join/${code}` })
      .then(
        ({ token }) => link({ code, token }),
        (error: unknown) => {
          report(error);
          return made.then((id) => remove({ id }));
        },
      )
      .catch(report);
  };
  return (
    <>
      <header className="groupHeader">
        <h2>Invite with a link</h2>
      </header>
      <div className="group">
        <div className="row">
          <span className="rowName">Whoever opens the link joins as</span>
          <RoleMenu roles={LINKED} role={role} onChange={setRole} />
        </div>
      </div>
      {failure === null ? null : <Banner failure={failure} />}
      <div className="linkActions">
        <button className="button primary block" type="button" onClick={invite}>
          <Icon name="link" size={18} />
          Share link
        </button>
      </div>
      <p className="footnote groupFoot">
        Share opens your system's share sheet, or copies the link where there is none. Each link
        adds one person. Turn a link off to stop anyone joining with it.
      </p>
      {open.results.length === 0 ? null : (
        <>
          <header className="groupHeader">
            <h2>Open links</h2>
          </header>
          <ul className="group">
            {open.results.map((each) => (
              <li key={each._id} className="row two">
                <span className="rowText">
                  <span className="rowName">Joins as {label(each.role)}</span>
                  <span className="rowSub">
                    {location.host}/join/{each.code}
                  </span>
                </span>
                <button
                  className="button quiet small"
                  type="button"
                  onClick={() =>
                    remove({ id: each._id }).catch((error: unknown) =>
                      setFailure(decodeFailure(error)),
                    )
                  }
                >
                  Turn off
                </button>
              </li>
            ))}
          </ul>
        </>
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
    <li className="row">
      <Person user={member.user} name={member.name} size={28} />
      <span className="rowText">
        <span className="rowName">{props.me ? "You" : member.name}</span>
        {props.sealed && !props.me && props.unverified ? (
          <span className="rowSub refused">
            Their key changed. Verify them again before sharing more.
          </span>
        ) : null}
      </span>
      {props.sealed && !props.me ? (
        <button className="button quiet small" type="button" onClick={props.onVerify}>
          Verify
        </button>
      ) : null}
      {props.owner && !props.me ? (
        <Menu.Root>
          <Menu.Trigger className="roleButton">
            {label(member.role)}
            <Icon name="expand" size={18} />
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
        <span className="rowValue">{label(member.role)}</span>
      )}
    </li>
  );
}

function RoleMenu<R extends Role>(props: {
  roles: readonly { role: R; label: string; body: string }[];
  role: R;
  onChange: (role: R) => void;
}): ReactElement {
  return (
    <Menu.Root>
      <Menu.Trigger className="roleButton field" type="button">
        {label(props.role)}
        <Icon name="expand" size={18} />
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Positioner className="positioner" side="bottom" align="end" sideOffset={4}>
          <Menu.Popup className="popup menu">
            {props.roles.map((each) => (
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
  return <>{answer === undefined || answer === null ? "" : title(answer.page) || "This space"}</>;
}

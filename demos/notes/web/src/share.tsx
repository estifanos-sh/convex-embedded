import { ChevronDown, ChevronLeft, Link2 } from "lucide-react";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Doc, Id } from "~convex/_generated/dataModel";
import { principal } from "~convex/lib/access";
import { invite as mint, state } from "~convex/_embedded/keys";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";

import { title } from "../../lib/workspace";
import { Group } from "./group";
import { Verify } from "./keys";
import { Person } from "./mark";
import { QrCode } from "./qr-code";
import { Banner, decodeFailure, Loading, Region, when, type Failure } from "./ui";

type Role = Doc<"members">["role"];

type Linked = Doc<"invites">["role"];

/** The last link this section minted: none yet, its code shown, or the refusal it met. */
type Minted =
  | { kind: "none" }
  | { kind: "shown"; link: string; role: Linked }
  | { kind: "failed"; failure: Failure };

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

/** A refusal of an invite link as the person reads it. */
function refusal(error: unknown): Failure {
  const failure = decodeFailure(error);
  switch (failure.code) {
    case "EMBEDDED_UNHELD":
      return {
        kind: "said",
        code: failure.code,
        message: "You're offline. Share a link once you're back online.",
      };
    case "EMBEDDED_INVALID_ARGUMENT":
      return {
        kind: "said",
        code: failure.code,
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
 * joins in the role it names (docs/spec/sync/keys.yaml, Invited). A sealed space's member is
 * also verified in person, which pins their account on this device so a key changed behind them
 * is caught (Trusted).
 */
export function ShareDialog(props: {
  space: Id<"spaces"> | null;
  me: string;
  onClose: () => void;
}): ReactElement {
  return (
    <Dialog
      open={props.space !== null}
      onOpenChange={(open) => (open ? undefined : props.onClose())}
    >
      <DialogContent className="max-h-[85dvh] overflow-y-auto sm:max-w-lg">
        {props.space === null ? null : (
          <Region>
            <Body space={props.space} me={props.me} />
          </Region>
        )}
      </DialogContent>
    </Dialog>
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
        <DialogHeader>
          <Button
            variant="ghost"
            size="sm"
            className="-ml-2 self-start"
            onClick={() => setVerifying(null)}
          >
            <ChevronLeft />
            Back
          </Button>
          <DialogTitle>Verify {verifying}</DialogTitle>
        </DialogHeader>
        <Verify name={verifying} />
      </>
    );
  return (
    <>
      <DialogHeader>
        <DialogTitle>
          {space.space.home === undefined ? (
            "Share this space"
          ) : (
            <HomeTitle id={space.space.home} />
          )}
        </DialogTitle>
        <DialogDescription>
          {sealed
            ? "Sealed: its pages open only on members' own devices."
            : "Shared: members read and write it on every device."}
        </DialogDescription>
      </DialogHeader>
      {failure === null ? null : <Banner failure={failure} />}
      {members.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        <Group
          label="Members"
          foot={
            sealed
              ? "Editors write pages. Viewers read them. Verify a member in person to be sure their devices are theirs."
              : "Editors write pages. Viewers read them."
          }
          rows={members.results.map((member) => (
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
        />
      )}
      {owner ? <Links space={props.space} /> : null}
    </>
  );
}

/**
 * The invite section: a role, one button that hands a fresh link to the platform's share and then
 * shows it as a code to scan, and the links nobody has joined by yet, each of which an owner turns
 * off. The app's row of a link is keyed by the token its mint answers once the keyring ordered its
 * `Invite`, which the joiner's `keys.unlock` of the link answers too, so the app draws no code of
 * its own; the code shown is the `link` the mint answers beside it (docs/spec/sync/keys.yaml,
 * Invited).
 */
function Links(props: { space: Id<"spaces"> }): ReactElement {
  const open = usePaginatedQuery(api.invites.list, { space: props.space }, { initialNumItems: 16 });
  const create = useMutation(api.invites.create);
  const remove = useMutation(api.invites.remove);
  const share = useMutation(mint);
  const [role, setRole] = useState<Linked>("editor");
  const [minted, setMinted] = useState<Minted>({ kind: "none" });
  const invite = (): void => {
    setMinted({ kind: "none" });
    share({ audience: props.space, url: `${location.origin}/join` })
      .then(async ({ token, link }) => {
        await create({ space: props.space, token, role });
        setMinted({ kind: "shown", link, role });
      })
      .catch((error: unknown) => setMinted({ kind: "failed", failure: refusal(error) }));
  };
  return (
    <>
      <Group
        label="Invite with a link"
        foot="Each link adds one person. Share opens your system's share sheet, or copies the link where there is none."
        rows={[
          <Item key="role" size="sm">
            <ItemContent>
              <ItemTitle>Joins as</ItemTitle>
            </ItemContent>
            <ItemActions>
              <RoleMenu roles={LINKED} role={role} onChange={setRole} />
            </ItemActions>
          </Item>,
        ]}
      />
      {minted.kind === "failed" ? <Banner failure={minted.failure} /> : null}
      <Button className="w-full" onClick={invite}>
        <Link2 />
        Share link
      </Button>
      {minted.kind === "shown" ? (
        <section className="flex flex-col items-center gap-2 rounded-lg border p-4 text-center">
          <QrCode text={minted.link} size={200} label="The link you just shared" />
          <p className="text-xs text-muted-foreground">
            Someone beside you can scan this to join as {label(minted.role)}. It's the link you just
            shared, so it adds one person too.
          </p>
        </section>
      ) : null}
      {open.results.length === 0 ? null : (
        <Group
          label="Open links"
          foot="Turn a link off to stop anyone joining with it."
          rows={open.results.map((each) => (
            <Item key={each._id} size="sm">
              <ItemContent>
                <ItemTitle>Joins as {label(each.role)}</ItemTitle>
                <ItemDescription>Made {when(each._creationTime)}</ItemDescription>
              </ItemContent>
              <ItemActions>
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() =>
                    remove({ id: each._id }).catch((error: unknown) =>
                      setMinted({ kind: "failed", failure: decodeFailure(error) }),
                    )
                  }
                >
                  Turn off
                </Button>
              </ItemActions>
            </Item>
          ))}
        />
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
    <Item size="sm">
      <Person user={member.user} name={member.name} size={28} />
      <ItemContent>
        <ItemTitle>{props.me ? "You" : member.name}</ItemTitle>
        {props.sealed && !props.me && props.unverified ? (
          <ItemDescription className="text-destructive">
            Their key changed. Verify them again before sharing more.
          </ItemDescription>
        ) : null}
      </ItemContent>
      <ItemActions>
        {props.sealed && !props.me ? (
          <Button variant="outline" size="sm" onClick={props.onVerify}>
            Verify
          </Button>
        ) : null}
        {props.owner && !props.me ? (
          <RoleMenu
            roles={ROLES}
            role={member.role}
            onChange={(role) => update({ id: member._id, role }).catch(props.onFailure)}
            onRemove={() => remove({ id: member._id }).catch(props.onFailure)}
          />
        ) : (
          <span className="text-sm text-muted-foreground">{label(member.role)}</span>
        )}
      </ItemActions>
    </Item>
  );
}

/** A role picker: the role on its trigger, each role with what it may do, and Remove for a member. */
function RoleMenu<R extends Role>(props: {
  roles: readonly { role: R; label: string; body: string }[];
  role: R;
  onChange: (role: R) => void;
  onRemove?: () => void;
}): ReactElement {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="sm" />}>
        {label(props.role)}
        <ChevronDown />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-56">
        <DropdownMenuRadioGroup
          value={props.role}
          onValueChange={(value) => {
            const picked = props.roles.find((each) => each.role === value);
            if (picked !== undefined) props.onChange(picked.role);
          }}
        >
          {props.roles.map((each) => (
            <DropdownMenuRadioItem key={each.role} value={each.role}>
              <span className="flex flex-col">
                {each.label}
                <span className="text-xs text-muted-foreground">{each.body}</span>
              </span>
            </DropdownMenuRadioItem>
          ))}
        </DropdownMenuRadioGroup>
        {props.onRemove === undefined ? null : (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem variant="destructive" onClick={props.onRemove}>
              Remove from space
            </DropdownMenuItem>
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** A space's name: its home page's title. */
function HomeTitle(props: { id: Id<"pages"> }): ReactElement {
  const answer = useQuery(api.pages.get, { id: props.id });
  return <>{answer === undefined || answer === null ? "" : title(answer.page) || "This space"}</>;
}

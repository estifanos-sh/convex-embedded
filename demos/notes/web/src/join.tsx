import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, type FormEvent, type ReactElement, type ReactNode } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { FieldError } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";

import { Viewfinder } from "./keys";
import { router, failures, joins } from "./lib/client";
import { useSignal } from "../../lib/hooks";
import { decodeInvite, GONE, invitation, invitedTo, type Invite } from "../../lib/invite";
import { Person } from "./mark";
import type { Failure } from "../../lib/failure";
import { Banner, Empty, Loading } from "./ui";
import { Submission } from "../../lib/submission";

/**
 * An invite link opened (docs/spec/sync/keys.yaml, Invited). Opening it files the join with the
 * link's text (`keys.unlock`), which answers the invite's token; the app's row of the invite is
 * read by that token: who invited, who is in the space, and one button, which runs the
 * application's own join (`spaces.join`), whose membership row admits it.
 */
export function Join(props: { invite: Invite }): ReactElement {
  useSignal(joins.state);
  const invite = props.invite;
  if (invite.kind === "cut")
    return (
      <Empty title="This link is missing its last part" body="Open the whole link you were sent." />
    );
  const opening = joins.of(invite.text);
  if (opening.kind === "opened") return <Invited token={opening.token} />;
  return (
    <Invite
      title="You're invited to a space"
      lede="Opening the link keeps it for you: nobody else can join with it after."
      failure={opening.kind === "failed" ? opening.failure : null}
    >
      <Button
        className="w-full"
        disabled={opening.kind === "asked"}
        onClick={() => joins.open(invite.text)}
      >
        {opening.kind === "asked" ? <Spinner /> : null}
        Open invite
      </Button>
      <NotNow />
    </Invite>
  );
}

/** The centered card every step of an invite stands in, fading in once. */
function Invite(props: {
  title: string;
  lede: string;
  failure: Failure | null;
  faces?: ReactNode;
  foot?: string;
  children: ReactNode;
}): ReactElement {
  return (
    <div className="flex justify-center px-6 pt-16 pb-24 max-md:px-3 max-md:pt-8">
      <Card className="w-full max-w-sm duration-300 animate-in fade-in-0 slide-in-from-bottom-2 motion-reduce:animate-none">
        <CardHeader>
          {props.faces}
          <CardTitle className="text-lg">{props.title}</CardTitle>
          <CardDescription>{props.lede}</CardDescription>
        </CardHeader>
        <CardContent className="flex flex-col gap-2">
          {props.failure === null ? null : <Banner failure={props.failure} />}
          {props.children}
        </CardContent>
        {props.foot === undefined ? null : (
          <CardFooter className="text-xs text-muted-foreground">{props.foot}</CardFooter>
        )}
      </Card>
    </div>
  );
}

function NotNow(): ReactElement {
  return (
    <Button variant="ghost" className="w-full" onClick={() => router.go({ kind: "home" })}>
      Not now
    </Button>
  );
}

/**
 * The invite `token` names, as the app's row of it says: `null` until the inviter's device wrote
 * the row, and again once someone else joined by the link or it was turned off.
 */
function Invited(props: { token: string }): ReactElement {
  const answer = useQuery(api.invites.get, { token: props.token });
  if (answer === undefined) return <Loading />;
  if (answer === null)
    return (
      <Empty title="This link doesn't work anymore" body={GONE}>
        <Button variant="outline" onClick={() => router.go({ kind: "home" })}>
          Go to Home
        </Button>
      </Empty>
    );
  return (
    <Invitation
      token={props.token}
      title={answer.title}
      space={answer.invite.space}
      inviter={answer.invite.name}
      role={answer.invite.role}
      member={answer.member}
    />
  );
}

function Invitation(props: {
  token: string;
  title: string | null;
  space: Id<"spaces">;
  inviter: string;
  role: "editor" | "viewer";
  member: boolean;
}): ReactElement {
  const members = usePaginatedQuery(
    api.invites.members,
    { token: props.token },
    { initialNumItems: 8 },
  );
  const join = useMutation(api.spaces.join);
  const [submission] = useState(() => new Submission((error) => failures.joining(error)));
  const joining = useSignal(submission.state);
  const open = (): void => router.go({ kind: "space", id: props.space });
  const run = async (): Promise<void> => {
    if (await submission.run(join({ token: props.token }))) open();
  };
  return (
    <Invite
      title={invitedTo(props.title)}
      lede={
        props.member
          ? "You're already in this space."
          : invitation(
              props.inviter,
              props.role,
              members.results.map((one) => one.name),
              members.status === "Exhausted",
            )
      }
      failure={joining.kind === "failed" ? joining.failure : null}
      faces={
        members.results.length === 0 ? undefined : (
          <div className="mb-2 flex -space-x-2 *:ring-2 *:ring-card">
            {members.results.map((one) => (
              <Person key={one.user} user={one.user} name={one.name} size={32} />
            ))}
          </div>
        )
      }
      foot="Once you've joined, you and the others edit together directly, even with no internet when you're in the same place."
    >
      {props.member ? (
        <Button className="w-full" onClick={open}>
          Open
        </Button>
      ) : (
        <>
          <Button className="w-full" disabled={joining.kind === "asked"} onClick={() => void run()}>
            {joining.kind === "asked" ? <Spinner /> : null}
            Join
          </Button>
          <NotNow />
        </>
      )}
    </Invite>
  );
}

/**
 * Scan to join: the camera reads an invite link's code, or the link is pasted, and this browser
 * opens it as it opens the link itself (docs/spec/sync/keys.yaml, Invited).
 */
export function ScanJoin(props: { open: boolean; onClose: () => void }): ReactElement {
  return (
    <Dialog open={props.open} onOpenChange={(open) => (open ? undefined : props.onClose())}>
      <DialogContent className="sm:max-w-md">
        <ScanEntry onClose={props.onClose} />
      </DialogContent>
    </Dialog>
  );
}

/**
 * What the scan dialog shows: the camera or the pasted link's field, each refused once a read was
 * no invite link, until the next read or a switch. The popup unmounts while the dialog is closed,
 * so each open starts at the camera.
 */
type Scan =
  | { kind: "scan" }
  | { kind: "type"; draft: string }
  | { kind: "wrong"; mode: { kind: "scan" } | { kind: "type"; draft: string } };

function ScanEntry(props: { onClose: () => void }): ReactElement {
  const [scan, setScan] = useState<Scan>({ kind: "scan" });
  const mode = scan.kind === "wrong" ? scan.mode : scan;
  const read = (link: string): void => {
    const invite = decodeInvite(link);
    if (invite?.kind !== "whole") {
      setScan({ kind: "wrong", mode });
      return;
    }
    props.onClose();
    location.assign(`${location.origin}/join#${invite.text}`);
  };
  return (
    <>
      <DialogHeader>
        <DialogTitle>Scan to join</DialogTitle>
        <DialogDescription>
          {mode.kind === "scan"
            ? "Scan the invite code a member of the space shows you."
            : "Paste the invite link a member of the space sent you."}
        </DialogDescription>
      </DialogHeader>
      {mode.kind === "scan" ? (
        <Viewfinder busy={false} onRead={read} />
      ) : (
        <form
          className="flex gap-2"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            read(mode.draft);
          }}
        >
          <Input
            aria-label="Invite link"
            aria-invalid={scan.kind === "wrong"}
            autoComplete="off"
            autoFocus
            spellCheck={false}
            placeholder="Invite link"
            value={mode.draft}
            onChange={(event) => {
              const draft = event.currentTarget.value;
              setScan(
                scan.kind === "wrong"
                  ? { kind: "wrong", mode: { kind: "type", draft } }
                  : { kind: "type", draft },
              );
            }}
          />
          <Button type="submit" disabled={mode.draft.trim() === ""}>
            Open
          </Button>
        </form>
      )}
      {scan.kind === "wrong" ? (
        <FieldError>That isn't an invite link. Scan the code a member shows from Share.</FieldError>
      ) : null}
      <Button
        variant="link"
        size="sm"
        className="self-center text-muted-foreground"
        onClick={() =>
          setScan(mode.kind === "scan" ? { kind: "type", draft: "" } : { kind: "scan" })
        }
      >
        {mode.kind === "scan" ? "Paste the link instead" : "Use the camera instead"}
      </Button>
    </>
  );
}

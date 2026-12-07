import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, type ReactElement } from "react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { unlock } from "~convex/_embedded/keys";

import { router } from "./lib/client";
import { Person } from "./mark";
import { Banner, decodeFailure, Empty, Loading, type Failure } from "./ui";

type Joining = { kind: "idle" } | { kind: "joining" } | { kind: "failed"; failure: Failure };

/** A refusal of a join as the person reads it. */
function refusal(error: unknown): Failure {
  const failure = decodeFailure(error);
  switch (failure.code) {
    case "EMBEDDED_PENDING":
      return { ...failure, message: "You're offline. Join once you're back online." };
    case "EMBEDDED_INVALID_ARGUMENT":
    case "NOT_FOUND":
      return {
        ...failure,
        message: "Someone else joined with this link, or it was turned off. Ask for a new one.",
      };
    default:
      return failure;
  }
}

/**
 * An invite link opened (docs/spec/sync/keys.yaml, Invited): who invited, who is in the space, and
 * one button. Joining files the join with the link's text (`keys.unlock`), then runs the
 * application's own join (`spaces.join`), whose membership row admits it.
 */
export function Join(props: { code: string; text: string }): ReactElement {
  const answer = useQuery(api.invites.get, { code: props.code });
  if (answer === undefined) return <Loading />;
  if (answer === null)
    return (
      <Empty
        title="This link doesn't work anymore"
        body="Someone else joined with it, or it was turned off. Ask for a new one."
      >
        <button className="button" type="button" onClick={() => router.go({ kind: "home" })}>
          Go to Notes
        </button>
      </Empty>
    );
  return (
    <Invitation
      code={props.code}
      text={props.text}
      title={answer.title}
      home={answer.home}
      inviter={answer.invite.name}
      role={answer.invite.role}
      member={answer.member}
    />
  );
}

function Invitation(props: {
  code: string;
  text: string;
  title: string | null;
  home: Id<"pages"> | null;
  inviter: string;
  role: "editor" | "viewer";
  member: boolean;
}): ReactElement {
  const members = usePaginatedQuery(
    api.invites.members,
    { code: props.code },
    { initialNumItems: 8 },
  );
  const file = useMutation(unlock);
  const join = useMutation(api.spaces.join);
  const [joining, setJoining] = useState<Joining>({ kind: "idle" });
  const open = (): void =>
    router.go(props.home === null ? { kind: "home" } : { kind: "page", id: props.home });
  const run = (): void => {
    setJoining({ kind: "joining" });
    file({ value: props.text })
      .then(() => join({ code: props.code }))
      .then(open, (error: unknown) => setJoining({ kind: "failed", failure: refusal(error) }));
  };
  const named = props.title === null || props.title === "" ? "A private space" : props.title;
  const verb = props.role === "editor" ? "edit" : "read";
  const people = members.results.map((one) => one.name);
  return (
    <div className="grouped join">
      <div className="faces">
        {members.results.map((one) => (
          <Person key={one.user} user={one.user} name={one.name} size={44} />
        ))}
      </div>
      <h1 className="largeTitle">{named}</h1>
      <p className="lede">
        {props.member
          ? "You're already in this space."
          : `${props.inviter} invited you to ${verb}.${among(people, members.status === "Exhausted")}`}
      </p>
      {joining.kind === "failed" ? <Banner failure={joining.failure} /> : null}
      {props.member ? (
        <button className="button primary block" type="button" onClick={open}>
          Open
        </button>
      ) : props.text === "" ? (
        <Banner
          failure={{
            code: undefined,
            message: "This link is missing its last part. Open the whole link you were sent.",
          }}
        />
      ) : (
        <div className="joinActions">
          <button
            className="button primary block"
            type="button"
            disabled={joining.kind === "joining"}
            onClick={run}
          >
            {joining.kind === "joining" ? <span className="spinner" /> : "Join"}
          </button>
          <button className="plainButton" type="button" onClick={() => router.go({ kind: "home" })}>
            Not now
          </button>
        </div>
      )}
      <p className="footnote">
        Once you've joined, you and the others edit together directly, even with no internet when
        you're in the same place.
      </p>
    </div>
  );
}

/** " Robel and Alex are in it.", from the names loaded so far; "and others" while more remain. */
function among(names: readonly string[], whole: boolean): string {
  if (names.length === 0) return "";
  const listed = whole ? names : [...names, "others"];
  const last = listed.at(-1);
  const said =
    listed.length === 1 ? (last ?? "") : `${listed.slice(0, -1).join(", ")} and ${last ?? ""}`;
  return ` ${said} ${listed.length === 1 && whole ? "is" : "are"} in it.`;
}

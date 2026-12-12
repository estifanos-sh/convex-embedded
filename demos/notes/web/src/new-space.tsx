import { FolderPlus, ShieldCheck, Users, type LucideIcon } from "lucide-react";
import { useState, type FormEvent, type ReactElement } from "react";

import { api } from "~convex/_generated/api";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from "@/components/ui/empty";
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldGroup,
  FieldLabel,
  FieldSet,
  FieldLegend,
  FieldTitle,
} from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { RadioGroup, RadioGroupItem } from "@/components/ui/radio-group";
import { Spinner } from "@/components/ui/spinner";

import { sealName } from "../../lib/name";

import { useLock } from "./keys";
import { client, router } from "./lib/client";
import { Banner, decodeFailure, type Attempt } from "./ui";

type Kind = "shared" | "private";

/**
 * Creates a space and opens its empty page list. A sealed space's name is sealed, so it is
 * created unnamed and its name sealed after: the deployment never holds it.
 */
async function create(kind: Kind, name: string): Promise<void> {
  const named = name.trim();
  const space = await client.mutation(api.spaces.create, {
    kind,
    name: kind === "private" ? "" : named,
  });
  if (kind === "private" && named !== "") await sealName(client, space, named);
  router.go({ kind: "space", id: space });
}

/** The two kinds of space, as the dialog offers them: Swift's labels and the sidebar's glyphs. */
const KINDS: readonly { kind: Kind; title: string; body: string; glyph: LucideIcon }[] = [
  {
    kind: "shared",
    title: "Shared",
    body: "Share it with a link. Search reads its text.",
    glyph: Users,
  },
  {
    kind: "private",
    title: "Sealed",
    body: "Sealed on your devices. Only members' devices can read it.",
    glyph: ShieldCheck,
  },
];

/** What blocks a create on a browser not yet added: it holds no key to seal a space with. */
const UNADDED = "Add this browser from one of your devices first.";

/** The new-space dialog, shared or sealed. */
export function NewSpace(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}): ReactElement {
  const [kind, setKind] = useState<Kind>("shared");
  const [name, setName] = useState("");
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const lock = useLock();
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setAttempt({ kind: "running" });
    try {
      await create(kind, name);
      setName("");
      setAttempt({ kind: "idle" });
      props.onOpenChange(false);
    } catch (error) {
      setAttempt({ kind: "failed", failure: decodeFailure(error) });
    }
  };
  const change = (open: boolean): void => {
    if (!open && attempt.kind === "failed") setAttempt({ kind: "idle" });
    props.onOpenChange(open);
  };
  return (
    <Dialog open={props.open} onOpenChange={change}>
      <DialogContent className="sm:max-w-md" showCloseButton={false}>
        <form className="contents" onSubmit={(event) => void submit(event)}>
          <DialogHeader>
            <DialogTitle>New space</DialogTitle>
            <DialogDescription>
              A space holds pages and the people you share them with.
            </DialogDescription>
          </DialogHeader>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="space-name">Name</FieldLabel>
              <Input
                id="space-name"
                autoFocus
                autoComplete="off"
                value={name}
                onChange={(event) => setName(event.currentTarget.value)}
              />
            </Field>
            <FieldSet>
              <FieldLegend variant="label">Kind</FieldLegend>
              <RadioGroup
                value={kind}
                onValueChange={(value) => setKind(value === "private" ? "private" : "shared")}
              >
                {KINDS.map((each) => (
                  <FieldLabel key={each.kind} htmlFor={`kind-${each.kind}`}>
                    <Field orientation="horizontal">
                      <each.glyph className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
                      <FieldContent>
                        <FieldTitle>{each.title}</FieldTitle>
                        <FieldDescription>{each.body}</FieldDescription>
                      </FieldContent>
                      <RadioGroupItem
                        value={each.kind}
                        id={`kind-${each.kind}`}
                        className="focus-visible:ring-0"
                      />
                    </Field>
                  </FieldLabel>
                ))}
              </RadioGroup>
            </FieldSet>
            {lock.kind === "locked" ? <FieldDescription>{UNADDED}</FieldDescription> : null}
            {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
          </FieldGroup>
          <DialogFooter>
            <DialogClose render={<Button type="button" variant="outline" />}>Cancel</DialogClose>
            <Button
              type="submit"
              disabled={
                attempt.kind === "running" || name.trim() === "" || lock.kind !== "unlocked"
              }
            >
              {attempt.kind === "running" ? <Spinner /> : null}
              Create space
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/**
 * The workspace before its first space: one field that names it and creates it shared, and the
 * dialog for a sealed one.
 */
export function FirstSpace(props: { onMore: () => void }): ReactElement {
  const [name, setName] = useState("");
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const lock = useLock();
  const submit = async (event: FormEvent): Promise<void> => {
    event.preventDefault();
    setAttempt({ kind: "running" });
    try {
      await create("shared", name);
    } catch (error) {
      setAttempt({ kind: "failed", failure: decodeFailure(error) });
    }
  };
  return (
    <Empty className="duration-300 animate-in fade-in-0 slide-in-from-bottom-2 motion-reduce:animate-none">
      <EmptyHeader>
        <EmptyMedia variant="icon">
          <FolderPlus />
        </EmptyMedia>
        <EmptyTitle>Make your first space</EmptyTitle>
        <EmptyDescription>
          A space holds your pages. Seal it to your own devices, or share it with people you invite.
        </EmptyDescription>
      </EmptyHeader>
      <EmptyContent>
        <form className="flex w-full gap-2" onSubmit={(event) => void submit(event)}>
          <Input
            aria-label="Space name"
            placeholder="Name your space"
            autoFocus
            autoComplete="off"
            value={name}
            onChange={(event) => setName(event.currentTarget.value)}
          />
          <Button
            type="submit"
            disabled={attempt.kind === "running" || name.trim() === "" || lock.kind !== "unlocked"}
          >
            {attempt.kind === "running" ? <Spinner /> : null}
            Create
          </Button>
        </form>
        {lock.kind === "locked" ? <p className="text-sm text-muted-foreground">{UNADDED}</p> : null}
        {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
        <Button variant="link" size="sm" className="text-muted-foreground" onClick={props.onMore}>
          Make a sealed space instead
        </Button>
      </EmptyContent>
    </Empty>
  );
}

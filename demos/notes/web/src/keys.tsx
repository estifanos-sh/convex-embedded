import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactElement,
} from "react";

import { api } from "~convex/_generated/api";
import { devices, remove, state, unlock } from "~convex/_embedded/keys";

import { decodeLock, decodeScanned, ordered, type Keys, type Lock } from "../../lib/devices";
import { Mark } from "../../lib/mark";
import { ChevronLeft, ChevronRight, Copy, ShieldCheck } from "lucide-react";

import { Alert, AlertAction, AlertDescription } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import { Item, ItemActions, ItemContent, ItemDescription, ItemTitle } from "@/components/ui/item";

import { Group } from "./group";
import { Scanner } from "./lib/scanner";
import { DeviceMark } from "./mark";
import { QrCode } from "./qr-code";
import { useShell } from "./shell";
import { Banner, decodeFailure, Loading, type Attempt, type Failure } from "./ui";

/** This device's lock as the Devices screen and the locked canvas read it. */
export function useLock(): Lock {
  return decodeLock(useQuery(state, {}));
}

/**
 * The text a locked device shows for its account's other device to scan, once the device answers
 * it (arch/tap-approval.md: `keys.state` gains `request`); `null` before then, or unlocked.
 */
function decodeRequest(keys: Keys | undefined): string | null {
  if (keys === undefined || !("request" in keys)) return null;
  return typeof keys.request === "string" ? keys.request : null;
}

/** `text` cut into groups of `size`, as a code is read aloud. */
function grouped(text: string, size: number, separator: string): string {
  const groups: string[] = [];
  for (let at = 0; at < text.length; at += size) groups.push(text.slice(at, at + size));
  return groups.join(separator);
}

/**
 * A refused code as the person reads it: `keys.unlock` refuses a value that is no code of this
 * account with `EMBEDDED_INVALID_ARGUMENT`.
 */
function unlocking(error: unknown): Failure {
  const failure = decodeFailure(error);
  return failure.code === "EMBEDDED_INVALID_ARGUMENT"
    ? {
        kind: "said",
        code: failure.code,
        message: "That code isn't for this account. Check it and try again.",
      }
    : failure;
}

/**
 * One way in for every code: the camera reads it, or the person types it. Either is the same
 * `keys.unlock({ value })`, which decodes the text by its kind (docs/spec/sync/keys.yaml, Unlock):
 * a link code or a recovery code on a locked device, a request, a recovery code or a fingerprint
 * on an unlocked one. `onRequest` takes a new device's request before it is sent, so the person
 * can compare its mark first.
 */
export function CodeEntry(props: {
  /** What a read code does here, said under the camera or the field. */
  hint: string;
  start?: "scan" | "type";
  onDone?: () => void;
  onRequest?: (text: string) => void;
}): ReactElement {
  const run = useMutation(unlock);
  const [mode, setMode] = useState<"scan" | "type">(props.start ?? "scan");
  const [draft, setDraft] = useState("");
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const submit = async (value: string): Promise<void> => {
    const text = value.trim();
    if (props.onRequest !== undefined && Mark.decode(text) !== undefined) {
      props.onRequest(text);
      return;
    }
    setAttempt({ kind: "running" });
    try {
      await run({ value: text });
      setDraft("");
      setAttempt({ kind: "idle" });
      props.onDone?.();
    } catch (error) {
      setAttempt({ kind: "failed", failure: unlocking(error) });
    }
  };
  const scanned = decodeScanned(draft);
  return (
    <div className="flex flex-col gap-3">
      {mode === "scan" ? (
        <Viewfinder busy={attempt.kind === "running"} onRead={(text) => void submit(text)} />
      ) : (
        <form
          className="flex gap-2"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            void submit(draft);
          }}
        >
          <Input
            className="font-mono tabular-nums"
            aria-label="Code"
            aria-invalid={attempt.kind === "failed"}
            autoComplete="off"
            autoFocus
            spellCheck={false}
            placeholder="Code"
            value={draft}
            onChange={(event) => setDraft(event.currentTarget.value)}
          />
          <Button type="submit" disabled={attempt.kind === "running" || draft.trim() === ""}>
            {attempt.kind === "running" ? <Spinner /> : null}
            {scanned?.kind === "fingerprint" ? "Verify" : "Use code"}
          </Button>
        </form>
      )}
      <p className="text-xs text-muted-foreground">{props.hint}</p>
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
      <Button
        variant="link"
        size="sm"
        className="self-center text-muted-foreground"
        onClick={() => setMode(mode === "scan" ? "type" : "scan")}
      >
        {mode === "scan" ? "Type the code instead" : "Use the camera instead"}
      </Button>
    </div>
  );
}

/** The camera's view while it looks for a code; a browser with no reader is told to type it. */
export function Viewfinder(props: { busy: boolean; onRead: (text: string) => void }): ReactElement {
  const video = useRef<HTMLVideoElement | null>(null);
  const onRead = useRef(props.onRead);
  useEffect(() => {
    onRead.current = props.onRead;
  }, [props.onRead]);
  const [scanner] = useState(() => new Scanner((text) => onRead.current(text)));
  const current = useSyncExternalStore(scanner.subscribe, () => scanner.state);
  useEffect(() => () => scanner.close(), [scanner]);
  if (current.kind === "unsupported")
    return (
      <div className="grid aspect-4/3 place-items-center rounded-lg bg-muted p-6 text-center text-sm text-muted-foreground">
        <p>This browser can't read codes with its camera. Type the code instead.</p>
      </div>
    );
  return (
    <div
      className="relative aspect-4/3 overflow-hidden rounded-lg bg-black"
      data-state={current.kind}
    >
      <video ref={video} className="size-full object-cover" muted playsInline />
      {current.kind === "live" ? null : (
        <div className="absolute inset-0 grid place-items-center p-6 text-center text-sm text-white">
          {current.kind === "denied" ? (
            <p>The camera is blocked. Allow it for this site, or type the code instead.</p>
          ) : current.kind === "asked" || props.busy ? (
            <Spinner />
          ) : (
            <Button
              variant="secondary"
              onClick={() => {
                if (video.current !== null) void scanner.open(video.current);
              }}
            >
              Turn on camera
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * A locked browser on Home or a sealed page: one line saying what waits, whose Add opens the way
 * in as a sheet. Shared spaces stay readable behind it; making a space and sealed content wait for the keys.
 */
export function AddNotice(props: { text: string }): ReactElement {
  const [open, setOpen] = useState(false);
  return (
    <Alert>
      <ShieldCheck />
      <AlertDescription>{props.text}</AlertDescription>
      <AlertAction>
        <Button variant="outline" size="sm" onClick={() => setOpen(true)}>
          Add this browser
        </Button>
      </AlertAction>
      <AddSheet open={open} onClose={() => setOpen(false)} />
    </Alert>
  );
}

/**
 * The way in for this browser, the same steps as the mobile apps' Add a device: its code with its
 * mark, which the other screen shows too, or a code scanned or typed here.
 */
function AddBrowser(props: { size: number }): ReactElement {
  const keys = useQuery(state, {});
  const listed = useQuery(devices, {});
  const [entering, setEntering] = useState<"recovery" | "code" | null>(null);
  if (keys === undefined) return <Loading />;
  const request = decodeRequest(keys);
  const saved = keys.kind === "locked" ? keys.recovery : null;
  const current = listed?.find((device) => device.current);
  if (entering !== null)
    return (
      <>
        <CodeEntry
          start={entering === "recovery" ? "type" : "scan"}
          hint={
            entering === "recovery"
              ? "Type the recovery code you wrote down when you made your first sealed space."
              : "On a device that opens your sealed spaces, open Settings, then Add a device, then Show a code."
          }
        />
        <Button variant="ghost" size="sm" className="self-start" onClick={() => setEntering(null)}>
          <ChevronLeft />
          Back
        </Button>
      </>
    );
  return (
    <>
      <DialogDescription>
        {request === null
          ? "Use a code from a device that already opens your sealed spaces, or your recovery code."
          : "Scan this with a phone or computer that already opens your sealed spaces."}
      </DialogDescription>
      {request === null ? null : (
        <div className="flex flex-col items-center gap-2 text-center">
          <QrCode
            text={request}
            size={props.size}
            label="This browser's code"
            {...(current === undefined ? {} : { mark: current.device })}
          />
          {current === undefined ? null : (
            <p className="text-xs text-muted-foreground">
              The other screen shows this same mark. If they match, it's this browser.
            </p>
          )}
        </div>
      )}
      <div className="flex flex-col gap-2 sm:flex-row">
        <Button variant="outline" className="flex-1" onClick={() => setEntering("code")}>
          Scan a code instead
        </Button>
        <Button variant="outline" className="flex-1" onClick={() => setEntering("recovery")}>
          Use a recovery code
        </Button>
      </div>
      {saved === null ? null : <SavedRecovery code={saved} />}
    </>
  );
}

/**
 * The recovery code this device's synced slot holds for its account, used with one press
 * (docs/spec/sync/keys.yaml, Recovery).
 */
function SavedRecovery(props: { code: string }): ReactElement {
  const run = useMutation(unlock);
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const use = (): void => {
    setAttempt({ kind: "running" });
    run({ value: props.code }).then(
      () => setAttempt({ kind: "idle" }),
      (error: unknown) => setAttempt({ kind: "failed", failure: unlocking(error) }),
    );
  };
  return (
    <>
      <Button variant="outline" disabled={attempt.kind === "running"} onClick={use}>
        {attempt.kind === "running" ? <Spinner /> : null}
        Use saved recovery code
      </Button>
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
    </>
  );
}

/** A browser not added yet, in Settings: one row, whose Add opens the way in as a sheet. */
function NotAdded(): ReactElement {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Group
        label="Devices"
        foot="Shared spaces open here. Making a space, and sealed ones, wait until a device that already opens your sealed spaces adds this browser."
        rows={[
          <Item key="add" size="sm">
            <ShieldCheck className="size-4 text-muted-foreground" />
            <ItemContent>
              <ItemTitle>This browser can't open sealed pages yet</ItemTitle>
            </ItemContent>
            <ItemActions>
              <Button size="sm" onClick={() => setOpen(true)}>
                Add
              </Button>
            </ItemActions>
          </Item>,
        ]}
      />
      <AddSheet open={open} onClose={() => setOpen(false)} />
    </>
  );
}

/** The way in for this browser, as a sheet over the screen that asked for it. */
export function AddSheet(props: { open: boolean; onClose: () => void }): ReactElement {
  return (
    <Dialog open={props.open} onOpenChange={(open) => (open ? undefined : props.onClose())}>
      <DialogContent className="max-h-[85dvh] overflow-y-auto sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Add this browser</DialogTitle>
        </DialogHeader>
        <AddBrowser size={200} />
      </DialogContent>
    </Dialog>
  );
}

/** The Devices section of Settings: every device under its mark, adding one, the recovery code. */
export function Devices(props: { name: string }): ReactElement {
  const keys = useQuery(state, {});
  const lock = decodeLock(keys);
  const listed = useQuery(devices, {});
  const drop = useMutation(remove);
  const [dialog, setDialog] = useState<"add" | "recovery" | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  if (lock.kind === "unloaded" || keys === undefined) return <Loading />;
  if (lock.kind === "locked") return <NotAdded />;
  return (
    <section className="flex flex-col gap-3">
      {listed === undefined ? (
        <Loading />
      ) : (
        <Group
          label="Devices"
          rows={ordered(listed).map((device) => (
            <Item key={device.device} size="sm">
              <DeviceMark device={device.device} size={32} />
              <ItemContent>
                <ItemTitle>{device.name || "Unnamed device"}</ItemTitle>
                {device.current ? <ItemDescription>This browser</ItemDescription> : null}
              </ItemContent>
              {device.current ? null : (
                <ItemActions>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => {
                      setFailure(null);
                      drop({ device: device.device }).catch((error: unknown) =>
                        setFailure(decodeFailure(error)),
                      );
                    }}
                  >
                    Remove
                  </Button>
                </ItemActions>
              )}
            </Item>
          ))}
        />
      )}
      {failure === null ? null : <Banner failure={failure} />}
      <Group
        foot="A device can open your sealed spaces only after one of these adds it."
        rows={[
          <Item
            key="add"
            size="sm"
            render={<button type="button" />}
            onClick={() => setDialog("add")}
          >
            <ItemContent>
              <ItemTitle>Add a device</ItemTitle>
            </ItemContent>
            <ChevronRight className="size-4 text-muted-foreground" />
          </Item>,
          ...(lock.recovery === null
            ? []
            : [
                <Item
                  key="recovery"
                  size="sm"
                  render={<button type="button" />}
                  onClick={() => setDialog("recovery")}
                >
                  <ItemContent>
                    <ItemTitle>Recovery code</ItemTitle>
                  </ItemContent>
                  <ItemActions className="text-sm text-muted-foreground">
                    Not written down yet
                  </ItemActions>
                  <ChevronRight className="size-4 text-muted-foreground" />
                </Item>,
              ]),
        ]}
      />
      <AddDevice
        open={dialog === "add"}
        name={props.name}
        link={keys.link}
        onClose={() => setDialog(null)}
      />
      {lock.recovery === null ? null : (
        <Recovery
          code={lock.recovery}
          open={dialog === "recovery"}
          onClose={() => setDialog(null)}
        />
      )}
    </section>
  );
}

type Addition =
  | { readonly kind: "scan" }
  | { readonly kind: "show" }
  | { readonly kind: "confirm"; readonly request: string };

/**
 * Adding a device: scan the code the new one shows, compare its mark, then add it. The mark is
 * read from the key the request carries, so the two screens draw the same one
 * (docs/spec/sync/keys.yaml, Approved). A device that cannot show a code scans this account's
 * link code instead.
 */
function AddDevice(props: {
  open: boolean;
  name: string;
  link: string | null;
  onClose: () => void;
}): ReactElement {
  const [step, setStep] = useState<Addition>({ kind: "scan" });
  const close = (): void => {
    setStep({ kind: "scan" });
    props.onClose();
  };
  return (
    <Dialog open={props.open} onOpenChange={(open) => (open ? undefined : close())}>
      <DialogContent className="max-h-[85dvh] overflow-y-auto sm:max-w-md">
        {step.kind === "confirm" ? (
          <Approve request={step.request} onDone={close} onCancel={close} />
        ) : step.kind === "show" && props.link !== null ? (
          <>
            <DialogHeader>
              <DialogTitle>Show a code</DialogTitle>
              <DialogDescription>
                On the new device, sign in as {props.name} and choose Scan a code instead. Then scan
                this code with it, or copy the code and type it there under Use a recovery code.
              </DialogDescription>
            </DialogHeader>
            <div className="flex justify-center">
              <QrCode text={props.link} size={200} label="Your account's link code" />
            </div>
            <DialogFooter>
              <Button variant="ghost" onClick={() => setStep({ kind: "scan" })}>
                Scan its code instead
              </Button>
              <Button
                variant="outline"
                onClick={() => void navigator.clipboard.writeText(props.link ?? "")}
              >
                <Copy />
                Copy code
              </Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader>
              <DialogTitle>Add a device</DialogTitle>
              <DialogDescription>
                On the new device, sign in as {props.name}. It shows a code: scan it here.
              </DialogDescription>
            </DialogHeader>
            <CodeEntry
              hint="You'll see its mark next, to check it's the one in your hand."
              onRequest={(request) => setStep({ kind: "confirm", request })}
              onDone={close}
            />
            {props.link === null ? null : (
              <Button
                variant="link"
                size="sm"
                className="-mt-3 self-center text-muted-foreground"
                onClick={() => setStep({ kind: "show" })}
              >
                No camera here? Show a code for it to scan
              </Button>
            )}
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}

/** The one security step: the new device's mark, what adding it gives it, and Add. */
function Approve(props: {
  request: string;
  onDone: () => void;
  onCancel: () => void;
}): ReactElement {
  const shell = useShell();
  const run = useMutation(unlock);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 64 });
  const [attempt, setAttempt] = useState<Attempt>({ kind: "idle" });
  const add = async (): Promise<void> => {
    setAttempt({ kind: "running" });
    try {
      await run({ value: props.request });
      shell.toast({ text: "Added the new device", tone: "plain" });
      props.onDone();
    } catch (error) {
      setAttempt({ kind: "failed", failure: decodeFailure(error) });
    }
  };
  const count = spaces.status === "Exhausted" ? spaces.results.length : null;
  const sealed = spaces.results.filter((space) => space.space.kind === "private").length;
  return (
    <>
      <DialogHeader className="items-center text-center sm:items-center sm:text-center">
        <DeviceMark device={props.request} size={56} label="The new device's mark" />
        <DialogTitle>Add the new device?</DialogTitle>
        <DialogDescription>Check that this mark matches the one on its screen.</DialogDescription>
      </DialogHeader>
      {count === null && sealed === 0 ? null : (
        <Group
          rows={[
            ...(count === null
              ? []
              : [
                  <Item key="reads" size="sm">
                    <ItemContent>
                      <ItemTitle>
                        {count === 1 ? "Reads your 1 space" : `Reads all ${count} spaces`}
                      </ItemTitle>
                      <ItemDescription>The same spaces this browser reads</ItemDescription>
                    </ItemContent>
                  </Item>,
                ]),
            ...(sealed === 0
              ? []
              : [
                  <Item key="sealed" size="sm">
                    <ShieldCheck className="size-4 text-muted-foreground" />
                    <ItemContent>
                      <ItemTitle>Opens sealed spaces</ItemTitle>
                      <ItemDescription>Their keys stay on your devices</ItemDescription>
                    </ItemContent>
                  </Item>,
                ]),
          ]}
        />
      )}
      {attempt.kind === "failed" ? <Banner failure={attempt.failure} /> : null}
      <DialogFooter>
        <Button variant="outline" onClick={props.onCancel}>
          Not now
        </Button>
        <Button disabled={attempt.kind === "running"} onClick={() => void add()}>
          {attempt.kind === "running" ? <Spinner /> : null}
          Add this device
        </Button>
      </DialogFooter>
    </>
  );
}

/** The recovery code, shown until it is typed back (keys.yaml, Recovery). */
function Recovery(props: { code: string; open: boolean; onClose: () => void }): ReactElement {
  const [confirming, setConfirming] = useState(false);
  const close = (): void => {
    setConfirming(false);
    props.onClose();
  };
  return (
    <Dialog open={props.open} onOpenChange={(open) => (open ? undefined : close())}>
      <DialogContent className="sm:max-w-md">
        <DialogHeader>
          <DialogTitle>Recovery code</DialogTitle>
          <DialogDescription>
            If you lose every device, this code opens your sealed spaces on a new one. Write it down
            and keep it somewhere safe. It stays here until you type it back.
          </DialogDescription>
        </DialogHeader>
        <p className="rounded-lg bg-muted p-4 text-center font-mono text-base tracking-wide break-all select-all">
          {props.code}
        </p>
        {confirming ? (
          <CodeEntry start="type" hint="Type the code you wrote down." onDone={close} />
        ) : (
          <Button className="w-full" onClick={() => setConfirming(true)}>
            I wrote it down
          </Button>
        )}
      </DialogContent>
    </Dialog>
  );
}

/**
 * Verifying a person in person: this account's fingerprint as a code and 40 digits, and the
 * other person's read back, which pins their account (keys.yaml, Trusted).
 */
export function Verify(props: { name: string }): ReactElement {
  const keys = useQuery(state, {});
  const [side, setSide] = useState<"mine" | "theirs">("mine");
  if (keys === undefined) return <Loading />;
  const digits = keys.fingerprint.replace(/\D/g, "");
  return side === "mine" ? (
    <div className="flex flex-col items-center gap-3 text-center">
      <QrCode text={keys.fingerprint} size={200} label="Your fingerprint" />
      <p className="font-mono text-sm tracking-wider tabular-nums">{grouped(digits, 5, " ")}</p>
      <p className="text-xs text-muted-foreground">
        Show this to {props.name}, then scan theirs. If the numbers match, their devices are theirs.
      </p>
      <Button variant="outline" onClick={() => setSide("theirs")}>
        Scan {props.name}'s code
      </Button>
    </div>
  ) : (
    <CodeEntry
      hint={`Scan ${props.name}'s code, or type their 40 digits.`}
      onDone={() => setSide("mine")}
    />
  );
}

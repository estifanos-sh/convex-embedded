import { useMutation, useQuery } from "convex/react";
import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactElement,
} from "react";

import { devices, remove, state, unlock } from "~convex/_embedded/keys";

import { decodeLock, decodeScanned, ordered, type Keys, type Lock } from "../../lib/devices";
import { Icon } from "./icon";
import { Scanner } from "./lib/scanner";
import { QrCode } from "./qr-code";
import { Banner, decodeFailure, Loading, type Failure } from "./ui";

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
 * One way in for every code: the camera reads it, or the person types it. Either is the same
 * `keys.unlock({ value })`, which decodes the text by its kind (docs/spec/sync/keys.yaml, Unlock):
 * a link code or a recovery code on a locked device, a request, a recovery code or a fingerprint
 * on an unlocked one.
 */
export function CodeEntry(props: {
  /** What a read code does here, said under the field. */
  hint: string;
  onDone?: () => void;
}): ReactElement {
  const run = useMutation(unlock);
  const [mode, setMode] = useState<"scan" | "type">("scan");
  const [draft, setDraft] = useState("");
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const submit = async (value: string): Promise<void> => {
    setBusy(true);
    setFailure(null);
    try {
      await run({ value: value.trim() });
      setDraft("");
      props.onDone?.();
    } catch (error) {
      setFailure(decodeFailure(error));
    } finally {
      setBusy(false);
    }
  };
  const scanned = decodeScanned(draft);
  return (
    <div className="codeEntry">
      <div className="segments" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={mode === "scan"}
          onClick={() => setMode("scan")}
        >
          <Icon name="scanCode" size={16} />
          Scan
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={mode === "type"}
          onClick={() => setMode("type")}
        >
          <Icon name="keyboard" size={16} />
          Type code
        </button>
      </div>
      {mode === "scan" ? (
        <Viewfinder busy={busy} onRead={(text) => void submit(text)} />
      ) : (
        <form
          className="codeForm"
          onSubmit={(event: FormEvent) => {
            event.preventDefault();
            void submit(draft);
          }}
        >
          <input
            className="input mono"
            aria-label="Code"
            autoComplete="off"
            spellCheck={false}
            placeholder="XXXXXXX-XXXXXXX-XXXXXX-XXXXXX"
            value={draft}
            onChange={(event) => setDraft(event.currentTarget.value)}
          />
          <button className="button primary" type="submit" disabled={busy || draft.trim() === ""}>
            {busy ? <span className="spinner" /> : null}
            {scanned?.kind === "fingerprint" ? "Verify" : "Use code"}
          </button>
        </form>
      )}
      <p className="footnote">{props.hint}</p>
      {failure === null ? null : <Banner failure={failure} />}
    </div>
  );
}

/** The camera's view while it looks for a code; a browser with no reader is told to type it. */
function Viewfinder(props: { busy: boolean; onRead: (text: string) => void }): ReactElement {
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
      <div className="viewfinder idle">
        <Icon name="scanCode" size={32} />
        <p>This browser can't read codes with its camera. Type the code instead.</p>
      </div>
    );
  return (
    <div className="viewfinder" data-state={current.kind}>
      <video ref={video} muted playsInline />
      {current.kind === "scanning" ? null : (
        <div className="viewfinderCover">
          {current.kind === "denied" ? (
            <p>{current.message}</p>
          ) : current.kind === "starting" || props.busy ? (
            <span className="spinner" />
          ) : (
            <button
              className="button primary"
              type="button"
              onClick={() => {
                if (video.current !== null) void scanner.open(video.current);
              }}
            >
              <Icon name="scanCode" size={18} />
              Start camera
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/**
 * The locked device's canvas: its request as a large code its account's other device scans
 * (arch/tap-approval.md), and the link-code way in, scanned or typed. Shared spaces stay usable
 * behind it; only private content waits for the keys.
 */
export function Locked(): ReactElement {
  const keys = useQuery(state, {});
  const [entering, setEntering] = useState(false);
  if (keys === undefined) return <Loading />;
  const request = decodeRequest(keys);
  return (
    <div className="locked">
      {request === null ? (
        <Icon name="sealed" size={48} className="lockedGlyph" />
      ) : (
        <QrCode text={request} size={280} label="This device's request" />
      )}
      <h2 className="lockedTitle">
        {request === null ? "This device is locked" : "Add this device from your other device"}
      </h2>
      <p className="lockedBody">
        {request === null
          ? "Your private spaces are encrypted. Scan the code another of your devices shows, or type it, to unlock them here."
          : "On a device you already use, open Settings, Devices, Add a device, and point it at this code."}
      </p>
      {entering ? (
        <CodeEntry hint="Use the code under Settings › Devices › Add a device on another of your devices." />
      ) : (
        <div className="actions">
          <button className="button primary" type="button" onClick={() => setEntering(true)}>
            <Icon name="scanCode" size={18} />
            Scan code
          </button>
          <button className="button" type="button" onClick={() => setEntering(true)}>
            <Icon name="keyboard" size={18} />
            Type code
          </button>
        </div>
      )}
      <p className="footnote">Lost every device? Use your recovery code.</p>
    </div>
  );
}

/** The Devices screen: every device by its label, adding one, and the recovery code. */
export function Devices(): ReactElement {
  const keys = useQuery(state, {});
  const lock = decodeLock(keys);
  const listed = useQuery(devices, {});
  const drop = useMutation(remove);
  const [adding, setAdding] = useState<"show" | "scan" | null>(null);
  const [failure, setFailure] = useState<Failure | null>(null);
  if (lock.kind === "loading" || keys === undefined) return <Loading />;
  if (lock.kind === "locked")
    return (
      <section className="settingsSection">
        <Locked />
      </section>
    );
  return (
    <>
      <section className="settingsSection">
        <header className="sectionHeader">
          <h2>Devices</h2>
          <div className="actions">
            <button className="button" type="button" onClick={() => setAdding("scan")}>
              <Icon name="scanCode" size={18} />
              Scan a code
            </button>
            <button className="button primary" type="button" onClick={() => setAdding("show")}>
              <Icon name="new" size={18} />
              Add a device
            </button>
          </div>
        </header>
        {adding === "show" && keys.link !== null ? (
          <div className="card addDevice">
            <QrCode text={keys.link} size={224} label="Your account's link code" />
            <div className="addDeviceCopy">
              <p className="code mono">{keys.link}</p>
              <p className="body">On your new device, sign in and scan this.</p>
              <div className="actions">
                <button
                  className="button"
                  type="button"
                  onClick={() => void navigator.clipboard.writeText(keys.link ?? "")}
                >
                  <Icon name="copy" size={18} />
                  Copy
                </button>
                <button className="button quiet" type="button" onClick={() => setAdding(null)}>
                  Done
                </button>
              </div>
            </div>
          </div>
        ) : null}
        {adding === "scan" ? (
          <div className="card">
            <CodeEntry
              hint="Point at the code your new device shows to add it to your account."
              onDone={() => setAdding(null)}
            />
          </div>
        ) : null}
        {listed === undefined ? (
          <Loading />
        ) : (
          <ul className="list">
            {ordered(listed).map((device) => (
              <li key={device.device} className="listRow">
                <Icon name="devices" size={20} />
                <span className="listLabel">{device.name || "Unnamed device"}</span>
                {device.current ? <span className="tag">This device</span> : null}
                {device.current ? null : (
                  <button
                    className="button quiet danger"
                    type="button"
                    onClick={() => {
                      setFailure(null);
                      drop({ device: device.device }).catch((error: unknown) =>
                        setFailure(decodeFailure(error)),
                      );
                    }}
                  >
                    Remove
                  </button>
                )}
              </li>
            ))}
          </ul>
        )}
        {failure === null ? null : <Banner failure={failure} />}
      </section>
      {lock.recovery === null ? null : <Recovery code={lock.recovery} />}
    </>
  );
}

/** The recovery code, shown once until it is typed back (keys.yaml, Recovery). */
function Recovery(props: { code: string }): ReactElement {
  const [confirming, setConfirming] = useState(false);
  return (
    <section className="settingsSection">
      <header className="sectionHeader">
        <h2>Recovery code</h2>
      </header>
      <div className="card recovery">
        <p className="body">
          If you lose every device, this code unlocks your private spaces on a new one. Write it
          down and keep it somewhere safe. It's shown until you type it back.
        </p>
        <p className="code mono">{props.code}</p>
        {confirming ? (
          <CodeEntry hint="Type the recovery code you wrote down." />
        ) : (
          <div className="actions">
            <button className="button primary" type="button" onClick={() => setConfirming(true)}>
              <Icon name="check" size={18} />I wrote it down
            </button>
          </div>
        )}
      </div>
    </section>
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
  return (
    <div className="verify">
      <div className="segments" role="tablist">
        <button
          type="button"
          role="tab"
          aria-selected={side === "mine"}
          onClick={() => setSide("mine")}
        >
          <Icon name="showCode" size={16} />
          My code
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={side === "theirs"}
          onClick={() => setSide("theirs")}
        >
          <Icon name="scanCode" size={16} />
          Scan
        </button>
      </div>
      {side === "mine" ? (
        <div className="verifyMine">
          <QrCode text={keys.fingerprint} size={224} label="Your fingerprint" />
          <p className="digits mono">{grouped(digits, 5, " ")}</p>
          <p className="footnote">Show this to {props.name}, and scan theirs.</p>
        </div>
      ) : (
        <CodeEntry
          hint={`Scan ${props.name}'s code, or type their 40 digits.`}
          onDone={() => setSide("mine")}
        />
      )}
    </div>
  );
}

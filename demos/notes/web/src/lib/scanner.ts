/** The Shape Detection API's barcode reader, where the browser has one. */
interface Detector {
  detect(source: HTMLVideoElement): Promise<readonly { readonly rawValue: string }[]>;
}

declare global {
  var BarcodeDetector: (new (options: { formats: string[] }) => Detector) | undefined;
}

/** Where the camera stands: not asked yet, asked, the stream given and the video starting on it,
 * reading frames (`frame` the callback asked for, which a read in flight replaces), or why it
 * cannot.
 * The stream and the video exist only while they are held, so a close releases what it holds. */
export type ScannerState =
  | { readonly kind: "idle" }
  | { readonly kind: "asked" }
  | { readonly kind: "granted"; readonly stream: MediaStream; readonly video: HTMLVideoElement }
  | {
      readonly kind: "live";
      readonly stream: MediaStream;
      readonly video: HTMLVideoElement;
      readonly frame: { id: number };
    }
  | { readonly kind: "unsupported" }
  | { readonly kind: "denied"; readonly message: string };

/**
 * The camera reading QR codes, through `BarcodeDetector` where the browser has it: each video
 * frame is read as it is presented (`requestVideoFrameCallback`), and the first code read is
 * handed on once. Typing the code is the same call, so a browser without a reader types it.
 */
export class Scanner {
  #state: ScannerState = { kind: "idle" };
  readonly #listeners = new Set<() => void>();

  constructor(private readonly read: (text: string) => void) {}

  get state(): ScannerState {
    return this.#state;
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  /** Shows the camera in `video` and reads codes from its frames until a code is read or closed. */
  async open(video: HTMLVideoElement): Promise<void> {
    const Reader = globalThis.BarcodeDetector;
    if (Reader === undefined || navigator.mediaDevices === undefined) {
      this.#write({ kind: "unsupported" });
      return;
    }
    if (this.#holds) return;
    this.#write({ kind: "asked" });
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: "environment" },
        audio: false,
      });
    } catch (error) {
      if (this.#state.kind === "asked")
        this.#write({
          kind: "denied",
          message: error instanceof Error ? error.message : String(error),
        });
      return;
    }
    if (this.#state.kind !== "asked") {
      for (const track of stream.getTracks()) track.stop();
      return;
    }
    const reader = new Reader({ formats: ["qr_code"] });
    video.srcObject = stream;
    const granted = { kind: "granted", stream, video } as const;
    this.#write(granted);
    try {
      await video.play();
    } catch {
      if (this.#stands(granted)) this.close();
      return;
    }
    if (!this.#stands(granted)) return;
    const frame = { id: 0 };
    const next = (): void => {
      frame.id = video.requestVideoFrameCallback(() => {
        void reader.detect(video).then(
          (codes) => {
            const text = codes[0]?.rawValue;
            if (this.#state.kind !== "live" || this.#state.stream !== stream) return;
            if (text === undefined) return next();
            this.close();
            this.read(text);
          },
          () => {
            if (this.#state.kind === "live" && this.#state.stream === stream) next();
          },
        );
      });
    };
    next();
    this.#write({ kind: "live", stream, video, frame });
  }

  close(): void {
    const held = this.#state;
    if (held.kind === "live") held.video.cancelVideoFrameCallback(held.frame.id);
    if (held.kind === "live" || held.kind === "granted") {
      for (const track of held.stream.getTracks()) track.stop();
      held.video.srcObject = null;
    }
    if (held.kind !== "unsupported") this.#write({ kind: "idle" });
  }

  /** Whether the camera is asked for or held, which a second open leaves as it is. */
  get #holds(): boolean {
    const { kind } = this.#state;
    return kind === "asked" || kind === "granted" || kind === "live";
  }

  /** Whether `state` still stands: no close or open replaced it while a wait ran. */
  #stands(state: ScannerState): boolean {
    return this.#state === state;
  }

  #write(state: ScannerState): void {
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}

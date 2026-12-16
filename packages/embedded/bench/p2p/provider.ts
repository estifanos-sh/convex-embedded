// The bench's passkey provider on iOS simulators (`bench/passkeys/ios`), as the pair harness
// (`bench/p2p.ts`) needs it before a simulator can sign up: the provider app built once, the
// relying party's well-known files served over HTTPS as the deployed domain serves them, and on
// each simulator the run's certificate authority trusted, the provider turned on, and the passkey
// sheet answered by the bench's UI test. A simulator reads a `?mode=developer` associated domain
// from the domain itself, with no switch: its `swcutil` has no `developer-mode` command. Never shipped: `bench/` alone imports it.
import { type ChildProcess, spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { lookup } from "node:dns/promises";
import { createServer, type Server } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

import { exec, ROOT } from "./host.ts";

const PROJECT = join(ROOT, "packages/embedded/bench/passkeys/ios");
/** The provider's container app, which also names the subsystem the provider logs under. */
const CONTAINER = "dev.convex.embedded.passkeys";
const PROVIDER = `${CONTAINER}.provider`;
/** The hang guard of the provider's election. */
const ENABLE_MS = 600_000;
/** The hang guard of swcd's association and of one sign-up sheet's answer. */
const STEP_MS = 300_000;

export class Provider {
  private readonly server: Server;
  private readonly derived: string;
  private readonly authority: string;
  /** The UI test or install last asked for, which the next one runs after. */
  private queue: Promise<unknown> = Promise.resolve();

  private constructor(server: Server, derived: string, authority: string) {
    this.server = server;
    this.derived = derived;
    this.authority = authority;
  }

  /**
   * Builds the provider under `target`, and serves `rpId`'s `/.well-known` files on port 443 from
   * the deployment's HTTP actions at `site`. The hosts file must send `rpId` here: only an
   * administrator writes it.
   */
  static async open(target: string, rpId: string, site: string): Promise<Provider> {
    const { address } = await lookup(rpId);
    if (address !== "127.0.0.1")
      throw new Error(`${rpId} resolves to ${address}: add "127.0.0.1 ${rpId}" to /etc/hosts`);
    const derived = join(target, "passkeys");
    await exec("xcodegen", ["generate", "--quiet"], { cwd: PROJECT });
    await exec("xcodebuild", [
      "-project",
      join(PROJECT, "Passkeys.xcodeproj"),
      "-scheme",
      "Passkeys",
      "-sdk",
      "iphonesimulator",
      "-arch",
      "arm64",
      "-derivedDataPath",
      derived,
      "-quiet",
      "build-for-testing",
    ]);
    const tls = join(derived, "tls", rpId);
    mkdirSync(tls, { recursive: true });
    const file = (name: string) => join(tls, name);
    if (!existsSync(file("leaf.pem"))) {
      writeFileSync(
        file("ext"),
        `subjectAltName=DNS:${rpId}\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n`,
      );
      const openssl = (...args: string[]) => exec("openssl", args, { cwd: tls });
      await openssl(
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-days",
        "300",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-subj",
        "/CN=Convex Embedded bench",
      );
      await openssl(
        "req",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "leaf.key",
        "-out",
        "leaf.csr",
        "-subj",
        `/CN=${rpId}`,
      );
      await openssl(
        "x509",
        "-req",
        "-in",
        "leaf.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "300",
        "-extfile",
        "ext",
        "-out",
        "leaf.pem",
      );
    }
    const server = createServer(
      { key: readFileSync(file("leaf.key")), cert: readFileSync(file("leaf.pem")) },
      (request, response) => {
        fetch(`${site}${request.url ?? "/"}`).then(
          async (answer) => {
            response.writeHead(answer.status, { "content-type": "application/json" });
            response.end(Buffer.from(await answer.arrayBuffer()));
          },
          () => response.writeHead(502).end(),
        );
      },
    );
    await new Promise<void>((resolve, reject) => {
      server.once("error", reject);
      server.listen(443, resolve);
    });
    return new Provider(server, derived, file("ca.pem"));
  }

  /**
   * Runs `setup`, a simulator's whole setup or teardown, after every one and UI test queued before
   * it, none beside it: two simulators readied at once (iOS 27.3) left CoreSimulator answering
   * neither, nor any later `simctl` call. {@link prepare} and {@link install} run inside it.
   */
  alone<T>(setup: () => Promise<T>): Promise<T> {
    return this.queued(setup);
  }

  /**
   * Readies a fresh simulator: the authority trusted, the provider installed and elected, each call
   * named to `stage` as it starts. Run inside {@link alone}.
   */
  async prepare(udid: string, stage: (what: string) => void): Promise<void> {
    stage("add-root-cert");
    await exec("xcrun", ["simctl", "keychain", udid, "add-root-cert", this.authority]);
    stage("install provider");
    await exec("xcrun", [
      "simctl",
      "install",
      udid,
      join(this.derived, "Build/Products/Debug-iphonesimulator/Passkeys.app"),
    ]);
    // Elects the credential provider extension directly through PlugInKit: iOS 27.0/27.1
    // simulators return false from `requestToTurnOnCredentialProviderExtension()` without raising
    // a prompt, whereas `pluginkit -e use` turns the extension on headlessly. The election is the
    // setting: the passkey sheet offers an elected provider with no launch of its container app.
    stage("pluginkit -e use");
    await this.follow(udid, 'process == "pkd"', "PlugInKit never held the provider elected", {
      ms: ENABLE_MS,
      start: () =>
        exec("xcrun", ["simctl", "spawn", udid, "pluginkit", "-e", "use", "-i", PROVIDER]),
      held: () => this.elected(udid),
    });
    stage("elected");
  }

  /**
   * Follows the lines `predicate` picks on `udid` until `held` answers true, as the event of the
   * work those lines log. Once `log stream` names its filter (on stderr) `start` runs, so no line
   * of its work is missed; then `held` is read, and read again after any line that came while a
   * read ran or once it ended. Fails, naming `failure` and its last lines, past `ms` or as the
   * stream ends; once settled, a read still running starts nothing.
   */
  private async follow(
    udid: string,
    predicate: string,
    failure: string,
    step: { ms: number; start: () => Promise<unknown>; held: () => Promise<boolean> },
  ): Promise<void> {
    const stream = spawn(
      "xcrun",
      ["simctl", "spawn", udid, "log", "stream", "--style", "compact", "--predicate", predicate],
      { stdio: ["ignore", "pipe", "pipe"] },
    );
    const out = createInterface({ input: stream.stdout ?? process.stdin });
    const err = createInterface({ input: stream.stderr ?? process.stdin });
    type State = "attaching" | "starting" | "reading" | "again" | "idle" | "settled";
    let state: State = "attaching";
    let guard: ReturnType<typeof setTimeout> | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        const seen: string[] = [];
        const settle = (error?: Error): void => {
          if (state === "settled") return;
          state = "settled";
          if (error === undefined) resolve();
          else reject(error);
        };
        const fail = (why: unknown): void =>
          settle(
            new Error(
              `${failure} on ${udid}: ${why instanceof Error ? why.message : String(why)} (${state}; last lines: ${seen.join(" / ")})`,
            ),
          );
        const read = (): void => {
          state = "reading";
          step.held().then((held) => {
            if (state === "settled") return;
            if (held) settle();
            else if (state === "again") read();
            else state = "idle";
          }, fail);
        };
        const heard = (line: string): void => {
          if (state === "settled") return;
          seen.push(line.slice(-160));
          if (seen.length > 8) seen.shift();
          if (state === "attaching" && line.includes("Filtering the log data")) {
            state = "starting";
            step.start().then(() => state === "starting" && read(), fail);
          } else if (state === "reading") state = "again";
          else if (state === "idle") read();
        };
        out.on("line", heard);
        err.on("line", heard);
        stream.once("close", () => fail("the log stream ended"));
        guard = setTimeout(() => fail(`not within ${step.ms} ms`), step.ms);
      });
    } finally {
      clearTimeout(guard);
      out.close();
      err.close();
      stream.kill();
    }
  }

  /** Whether PlugInKit on `udid` holds the provider extension elected for use (`+`). */
  private async elected(udid: string): Promise<boolean> {
    const shown = await exec("xcrun", ["simctl", "spawn", udid, "pluginkit", "-m", "-i", PROVIDER]);
    return /^\s*\+/m.test(shown);
  }

  /**
   * Installs `app` on `udid` and returns once the simulator's swcd holds the app's webcredentials
   * association with the relying party checked, which it makes only after the install; a passkey
   * request before that fails (`ASAuthorizationError` 1004). swcd's lines are the event of its work.
   */
  async install(udid: string, app: string): Promise<void> {
    const bundle = (
      await exec("plutil", ["-extract", "CFBundleIdentifier", "raw", join(app, "Info.plist")])
    ).trim();
    await this.follow(udid, 'process == "swcd"', `swcd never held ${bundle}'s association`, {
      ms: STEP_MS,
      start: () => exec("xcrun", ["simctl", "install", udid, app]),
      held: () => this.associated(udid, bundle),
    });
  }

  /** Whether swcd's table on `udid` holds `bundle`'s webcredentials association, checked. */
  private async associated(udid: string, bundle: string): Promise<boolean> {
    // A path with no leading `/` resolves inside the simulator; the host's own swcutil does not run there.
    const shown = await exec(
      "xcrun",
      [
        "simctl",
        "spawn",
        udid,
        `System/Library/PrivateFrameworks/SharedWebCredentials.framework/Support/swcutil`,
        "show",
      ],
      { cwd: tmpdir() },
    );
    return shown
      .split(/^-+$/m)
      .some(
        (entry) =>
          /Service:\s+webcredentials/.test(entry) &&
          new RegExp(`App ID:\\s+\\S+\\.${bundle.replaceAll(".", "\\.")}\\s`).test(entry) &&
          /Last Checked:/.test(entry),
      );
  }

  /**
   * Answers the passkey sheet `bundle` raises on `udid` until the provider has completed the
   * sign-up (`passkeys registered`), after every UI test queued before it; started before the app
   * is launched, so no sheet comes before the test is looking. The provider's `passkeys refused`,
   * the test ending by itself, the stream ending, `cancel` or the guard fails it, and the queue goes on only
   * once the test's process has closed: two test sessions over one derived data directory block
   * each other.
   */
  answer(udid: string, bundle: string, cancel: AbortSignal): Promise<void> {
    return this.queued(
      () =>
        new Promise<void>((resolve, reject) => {
          const stream = spawn(
            "xcrun",
            [
              "simctl",
              "spawn",
              udid,
              "log",
              "stream",
              "--style",
              "compact",
              "--predicate",
              `subsystem == "${CONTAINER}"`,
            ],
            { stdio: ["ignore", "pipe", "pipe"] },
          );
          const out = createInterface({ input: stream.stdout ?? process.stdin });
          const err = createInterface({ input: stream.stderr ?? process.stdin });
          const output: Buffer[] = [];
          const told = () => Buffer.concat(output).toString().slice(-2000);
          type State =
            | { kind: "unattached" }
            | { kind: "asked"; run: ChildProcess }
            | { kind: "stopped"; run: ChildProcess; failure: Error | undefined }
            | { kind: "settled" };
          let state: State = { kind: "unattached" };
          const settle = (failure: Error | undefined): void => {
            if (state.kind === "settled") return;
            state = { kind: "settled" };
            clearTimeout(guard);
            out.close();
            err.close();
            stream.kill();
            if (failure === undefined) resolve();
            else reject(failure);
          };
          // Ends the test: once it has closed, `failure` (none for a sign-up held) settles the answer.
          const stop = (failure: Error | undefined, signal: NodeJS.Signals): void => {
            if (state.kind === "asked") {
              state = { kind: "stopped", run: state.run, failure };
              // xcodebuild cancels a test run on SIGINT, ending its session on the simulator.
              state.run.kill(signal);
            } else if (state.kind === "stopped") {
              state = { ...state, failure: state.failure ?? failure };
              state.run.kill(signal);
            } else settle(failure);
          };
          const failed = (why: string) => new Error(`Sheets/testAnswer on ${udid}: ${why}`);
          const begin = (): void => {
            const run = spawn(
              "xcodebuild",
              [
                "test-without-building",
                "-project",
                join(PROJECT, "Passkeys.xcodeproj"),
                "-scheme",
                "Passkeys",
                "-destination",
                `id=${udid}`,
                "-derivedDataPath",
                this.derived,
                "-only-testing:PasskeysUITests/Sheets/testAnswer",
              ],
              {
                env: { ...process.env, TEST_RUNNER_NOTES_BUNDLE: bundle },
                stdio: ["ignore", "pipe", "pipe"],
              },
            );
            run.stdout?.on("data", (chunk: Buffer) => output.push(chunk));
            run.stderr?.on("data", (chunk: Buffer) => output.push(chunk));
            run.once("close", () => {
              if (state.kind === "stopped") settle(state.failure);
              else settle(failed(`ended unanswered: ${told()}`));
            });
            state = { kind: "asked", run };
          };
          const heard = (line: string): void => {
            if (state.kind === "unattached" && line.includes("Filtering the log data")) begin();
            else if (state.kind !== "asked") return;
            else if (line.includes("passkeys registered")) stop(undefined, "SIGINT");
            else if (line.includes("passkeys refused"))
              stop(failed(`the provider refused the sign-up: ${line.slice(-200)}`), "SIGINT");
          };
          out.on("line", heard);
          err.on("line", heard);
          stream.once("close", () => stop(failed("the log stream ended"), "SIGINT"));
          cancel.addEventListener("abort", () => stop(failed("cancelled"), "SIGINT"), {
            once: true,
          });
          const guard = setTimeout(
            () => stop(failed(`not within ${STEP_MS} ms: ${told()}`), "SIGKILL"),
            STEP_MS,
          );
        }),
    );
  }

  close(): void {
    this.server.close();
  }

  /**
   * Runs `make` after everything queued before it: test sessions over one derived data directory
   * block one another, each waiting for the other to end.
   */
  private queued<T>(make: () => Promise<T>): Promise<T> {
    const next = this.queue.then(make);
    this.queue = next.catch(() => undefined);
    return next;
  }
}

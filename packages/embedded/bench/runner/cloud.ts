/** A Convex cloud preview `run.ts --venue cloud` runs on: no `/metrics`, no restart, no SQLite file. */
export class Cloud {
  readonly url: string;
  readonly name: string;

  private constructor(url: string, name: string) {
    this.url = url;
    this.name = name;
  }

  static decode(this: void, input: string): Cloud | undefined {
    const name = /^https:\/\/([a-z]+-[a-z]+-\d+)\.convex\.cloud\/?$/.exec(input)?.[1];
    return name === undefined ? undefined : new Cloud(`https://${name}.convex.cloud`, name);
  }

  get env(): Record<string, string> {
    return {
      CONVEX_DEPLOYMENT: `preview:${this.name}`,
      CONVEX_DEPLOY_KEY: "",
      CONVEX_SELF_HOSTED_URL: "",
      CONVEX_SELF_HOSTED_ADMIN_KEY: "",
    };
  }

  /** `convex deploy` ignores `CONVEX_DEPLOYMENT` and lands on prod, so a push proves its target. */
  deployed(transcript: string): boolean {
    const named = new Set(transcript.match(/https:\/\/[a-z]+-[a-z]+-\d+\.convex\.cloud/g) ?? []);
    return named.size === 1 && named.has(this.url);
  }
}

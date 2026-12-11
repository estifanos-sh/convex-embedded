import type { Located } from "../../../../../../docs/spec/runtime/shim.yaml";
/** {@link Located} */
export class Tag {
  constructor(
    public language: string,
    public script: string,
    public region: string,
    public variants: string[],
    readonly attributes: string[],
    readonly keywords: Map<string, string>,
    readonly others: string[],
  ) {}

  /** {@link Located} */
  static parse(tag: string): Tag {
    const subtags = tag.split("-");
    const language = subtags[0] ?? "und";
    let at = 1;
    let script = "";
    let region = "";
    const variants: string[] = [];
    if (/^[a-zA-Z]{4}$/.test(subtags[at] ?? "")) script = subtags[at++] ?? "";
    if (/^(?:[a-zA-Z]{2}|[0-9]{3})$/.test(subtags[at] ?? "")) region = subtags[at++] ?? "";
    while (at < subtags.length && (subtags[at] ?? "").length > 1)
      variants.push(subtags[at++] ?? "");
    const attributes: string[] = [];
    const keywords = new Map<string, string>();
    const others: string[] = [];
    while (at < subtags.length) {
      const singleton = subtags[at] ?? "";
      if (singleton === "x") {
        others.push(subtags.slice(at).join("-"));
        break;
      }
      let end = at + 1;
      while (end < subtags.length && (subtags[end] ?? "").length > 1) end += 1;
      if (singleton === "u") {
        let inner = at + 1;
        while (inner < end && (subtags[inner] ?? "").length > 2)
          attributes.push(subtags[inner++] ?? "");
        while (inner < end) {
          const key = subtags[inner++] ?? "";
          const values: string[] = [];
          while (inner < end && (subtags[inner] ?? "").length > 2)
            values.push(subtags[inner++] ?? "");
          if (!keywords.has(key)) keywords.set(key, values.join("-"));
        }
      } else {
        others.push(subtags.slice(at, end).join("-"));
      }
      at = end;
    }
    return new Tag(language, script, region, variants, attributes, keywords, others);
  }

  /** {@link Located} */
  get base(): string {
    return [this.language, this.script, this.region, ...this.variants]
      .filter((part) => part !== "")
      .join("-");
  }

  /** {@link Located} */
  toString(): string {
    const extensions = [...this.others];
    if (this.attributes.length > 0 || this.keywords.size > 0) {
      const parts = ["u", ...this.attributes];
      for (const key of [...this.keywords.keys()].sort()) {
        parts.push(key);
        const value = this.keywords.get(key);
        if (value !== undefined && value !== "") parts.push(value);
      }
      extensions.push(parts.join("-"));
    }
    extensions.sort((a, b) => (a[0] === "x" ? 1 : b[0] === "x" ? -1 : a < b ? -1 : a > b ? 1 : 0));
    return [this.base, ...extensions].join("-");
  }
}

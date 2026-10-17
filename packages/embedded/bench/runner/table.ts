/** Rows of cells as aligned plain text: a title, the header, the rows and a caption. */
export class Table {
  readonly columns: readonly string[];
  readonly rows: readonly (readonly string[])[];
  readonly title: string;
  /** Indexes of the columns aligned right (numbers). */
  readonly right: ReadonlySet<number>;
  readonly caption: string;

  constructor(
    columns: readonly string[],
    rows: readonly (readonly string[])[],
    title: string,
    right: Iterable<number> = [],
    caption = "",
  ) {
    this.columns = columns;
    this.rows = rows;
    this.title = title;
    this.right = new Set(right);
    this.caption = caption;
  }

  get text(): string {
    const all = [this.columns, ...this.rows];
    const widths = this.columns.map((_, index) =>
      Math.max(...all.map((row) => (row[index] ?? "").length)),
    );
    const lines = all.map((row) =>
      widths
        .map((width, index) =>
          this.right.has(index)
            ? (row[index] ?? "").padStart(width)
            : (row[index] ?? "").padEnd(width),
        )
        .join("  ")
        .trimEnd(),
    );
    return [this.title, ...lines, ...(this.caption === "" ? [] : [this.caption]), ""].join("\n");
  }

  /** Numbers as Python's `{:,.Nf}` wrote them: grouped thousands, `digits` decimals. */
  static number(value: number, digits = 0): string {
    return value.toLocaleString("en-US", {
      minimumFractionDigits: digits,
      maximumFractionDigits: digits,
    });
  }
}

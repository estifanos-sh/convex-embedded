/** A cell's text: BlockNote's inline content, or a cell holding it. */
function cellText(cell: unknown): string {
  if (typeof cell === "string") return cell;
  if (Array.isArray(cell)) return cell.map(cellText).join("");
  if (typeof cell !== "object" || cell === null) return "";
  if ("text" in cell && typeof cell.text === "string") return cell.text;
  if ("content" in cell) return cellText(cell.content);
  return "";
}

/** A table block's cells as text, row by row, as BlockNote stores a table; none for anything else. */
export function decodeTable(table: unknown): string[][] {
  if (typeof table !== "object" || table === null || !("rows" in table)) return [];
  if (!Array.isArray(table.rows)) return [];
  return table.rows.map((row: unknown) =>
    typeof row === "object" && row !== null && "cells" in row && Array.isArray(row.cells)
      ? row.cells.map(cellText)
      : [],
  );
}

function cellText(cell: unknown): string {
  if (typeof cell === "string") return cell;
  if (Array.isArray(cell)) return cell.map(cellText).join("");
  if (typeof cell !== "object" || cell === null) return "";
  if ("text" in cell && typeof cell.text === "string") return cell.text;
  if ("content" in cell) return cellText(cell.content);
  return "";
}

export function decodeTable(table: unknown): string[][] {
  if (typeof table !== "object" || table === null || !("rows" in table)) return [];
  if (!Array.isArray(table.rows)) return [];
  return table.rows.map((row: unknown) =>
    typeof row === "object" && row !== null && "cells" in row && Array.isArray(row.cells)
      ? row.cells.map(cellText)
      : [],
  );
}

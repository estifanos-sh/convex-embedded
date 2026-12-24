/** docs/spec/fields/log.yaml, Snapshot */
export async function first<T>(rows: AsyncIterable<T>): Promise<T | null> {
  for await (const row of rows) return row;
  return null;
}

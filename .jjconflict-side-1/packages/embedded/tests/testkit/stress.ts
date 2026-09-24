export function identityRowPartitions(rows: number) {
  const first = Math.floor(rows / 3);
  const second = Math.floor((rows * 2) / 3);
  return [
    { identity: "unauthenticated", from: 0, to: first },
    { identity: "stress:a", from: first, to: second },
    { identity: "stress:b", from: second, to: rows },
  ] as const;
}

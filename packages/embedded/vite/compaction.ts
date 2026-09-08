export const compactionProject = {
  test: {
    environment: "node",
    fileParallelism: false,
    include: ["tests/bench/compaction.ts"],
    name: "compaction",
    testTimeout: 3_600_000,
  },
};

import { cronJobs } from "convex/server";

import { internal } from "./_generated/api";

const crons = cronJobs();

crons.interval(
  "retire expired replay envelopes",
  { minutes: 5 },
  internal.protocol.replaySweep,
  {},
);

export default crons;

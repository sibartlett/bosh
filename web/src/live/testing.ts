// The group as seen by Casting, its controller and a selected browser.
export const groupDevices = {
  "GET /api/v1/playback/groups": () => ({
    status: 200,
    body: { groups: [], devices: ["a", "b"].map((id) => ({ id, name: id, available: true, synchronized: true })) },
  }),
};
export const sessionStart = "POST /api/v1/playback/synchronized-sessions";

export function playingGroup(atLive: boolean) {
  return {
    id: "together",
    work: "ch101",
    position_ms: 11500,
    mode: "play",
    members: ["a", "b"].map((target) => ({ target, status: "in_sync", confirmed: true })),
    live: { name: "Seven", start_ms: 0, edge_ms: atLive ? 12000 : 25000 },
  };
}

export const livePlan = {
  session: "group",
  ticket: "private",
  revision: 1,
  mode: "prepare",
  at_ms: 1000,
  position_ms: 5000,
  rate_per_mille: 1000,
  status: "waiting",
  live: {
    channel: "ch101",
    name: "Seven",
    playback: "session",
    stream: "/live/streams/sample/",
    origin_ms: 0,
    first: 0,
    start_ms: 0,
    edge_ms: 5000,
  },
};

export const preparingGroup = {
  [sessionStart + "/group"]: () => ({ status: 409, body: { code: "conflict", message: "Change refused." } }),
  "GET /api/v1/playback/synchronized-sessions": () => ({
    status: 200,
    body: [
      {
        id: "group",
        work: "ch101",
        saved_group: { name: "Match day" },
        members: ["a", "b"].map((target) => ({ target, status: "waiting" })),
        live: { name: "Seven", start_ms: 0, edge_ms: 5000 },
        mode: "prepare",
      },
    ],
  }),
  "GET /api/v1/time": () => ({ status: 200, body: { at_ms: Math.round(performance.now()) + 1000 } }),
};

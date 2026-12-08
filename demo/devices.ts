import type { components } from "../web/src/schema";

type Schema = components["schemas"];
export const casting = { casting: true, reachable: true, docker_bridge: false } satisfies Schema["NetworkStatus"];
export const devices: Schema["CastDevice"][] = [
  { id: "cast:demo-den", name: "Den TV", protocol: "cast", model: "Chromecast", added: true },
  {
    id: "airplay:demo-living-room",
    name: "Living Room Apple TV",
    protocol: "airplay",
    model: "Apple TV 4K",
    paired: true,
    added: true,
  },
];

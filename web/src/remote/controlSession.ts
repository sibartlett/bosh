import { api, call } from "../api";
import type { components } from "../schema";

export const controlSession = (id: string, body: components["schemas"]["Control"]) =>
  call(api.POST("/api/v1/playback/synchronized-sessions/{id}", { params: { path: { id } }, body }));

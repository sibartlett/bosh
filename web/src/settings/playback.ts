// Settings → Playback's settings, as asked for: here so Activity's download
// queue reads the space for downloads without loading the area.
import { api, call } from "../api";

export const playbackQuery = {
  queryKey: ["settings", "playback"],
  queryFn: () => call(api.GET("/api/v1/playback/settings")),
};

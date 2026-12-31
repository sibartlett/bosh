import type { Receiver } from "../../player/synchronized";
import type { Stream } from "./stream";

// Only this load's origin translates currentTime. The newest advertised
// origin only sets the starting point for a new load.
export function followChannel(
  receiver: Receiver,
  video: HTMLVideoElement,
  waiting: (yes: boolean) => void,
  muted: () => void,
): Stream {
  let closed = false;
  let destroy = () => {};
  let origin = 0;
  const position = () => origin + video.currentTime * 1000;
  const edge = () => receiver.plan.live?.edge_ms ?? 0;
  const ready = () => waiting(false);
  const stalled = () => waiting(true);
  const failed = () => {
    if (!closed) receiver.fail(receiver.plan.live?.playback);
  };
  void import("hls.js")
    .then(({ default: Hls }) => {
      const live = receiver.plan.live;
      if (closed || !live) return;
      origin = live.origin_ms;
      const hls = new Hls({
        enableWorker: false,
        liveDurationInfinity: true,
        startPosition: Math.max(0, (receiver.plan.position_ms - origin) / 1000),
        lowLatencyMode: false,
        maxLiveSyncPlaybackRate: 1,
      });
      let detach: (() => void) | undefined;
      destroy = () => {
        detach?.();
        video.removeEventListener("canplay", ready);
        video.removeEventListener("waiting", stalled);
        video.removeEventListener("error", failed);
        hls.destroy();
      };
      video.addEventListener("canplay", ready);
      video.addEventListener("waiting", stalled);
      video.addEventListener("error", failed);
      hls.on(Hls.Events.ERROR, (_, error) => {
        if (error.fatal) failed();
      });
      hls.once(Hls.Events.LEVEL_LOADED, (_, data) => {
        if (data.details.startSN !== live.first) failed();
      });
      const seek = (ms: number) => {
        video.currentTime = Math.max(0, (ms - origin) / 1000);
      };
      video.addEventListener(
        "loadedmetadata",
        () => {
          if (!closed) detach = receiver.attach({ video, position, seek }, live.playback, muted);
        },
        { once: true },
      );
      hls.attachMedia(video);
      hls.loadSource(`${live.stream}g${live.first}-${receiver.plan.ticket}.m3u8`);
    })
    .catch(failed);
  return {
    behind: () => Math.max(0, edge() - receiver.seekFrom(position())),
    seekBehind: (ms) => void receiver.control({ action: "seek", position_ms: Math.round(edge() - ms) }).catch(() => {}),
    close: () => {
      closed = true;
      destroy();
    },
  };
}

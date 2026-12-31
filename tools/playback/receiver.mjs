// Bundle with Bun. Use the actual receiver and media element on a blank
// same-origin page so the benchmark samples independently of sync reports.
import Hls from "../../web/node_modules/hls.js";
import { setApiTransport } from "../../web/src/api";
import { Receiver } from "../../web/src/player/synchronized";

setApiTransport((req) => {
  req.headers.set("X-Requested-With", "web");
  return fetch(req);
});

window.openPlayer = ({ work, convert, stall }) =>
  new Promise((resolve, reject) => {
    const device = crypto.randomUUID();
    const video = document.body.appendChild(document.createElement("video"));
    video.muted = true;
    const socket = new WebSocket("ws://" + location.host + "/api/v1/remote");
    let receiver, stream;
    let rate = 1000,
      changes = 0,
      corrections = 0;
    video.onratechange = () => changes++;
    video.onerror = () => (window.failed = true);
    window.counts = () => ({ changes, corrections });
    window.drain = () => {
      video.addEventListener("waiting", () => (window.dry = true), { once: true });
      stream.stopLoad();
    };
    window.refill = () => stream.startLoad(video.currentTime, true);
    const sync = async (plan) => {
      if (!plan.ticket) {
        receiver?.close();
        receiver = undefined;
        return;
      }
      if (rate === 1000 && plan.rate_per_mille !== 1000) corrections++;
      rate = plan.rate_per_mille;
      if (receiver) return receiver.update(plan);
      const result = await fetch("/api/v1/play", {
        method: "POST",
        headers: { "X-Requested-With": "web", "Content-Type": "application/json" },
        body: JSON.stringify({
          work,
          device,
          sync_ticket: plan.ticket,
          profile: {
            containers: ["mp4"],
            video: [{ codec: "h264", profiles: convert ? ["Baseline"] : undefined }],
            audio_decode: ["aac"],
            hls: { segments: ["ts", "fmp4"], variants: true },
            seamless_switch: false,
          },
        }),
      });
      const item = await result.json();
      if (item.method !== (convert ? "transcode" : "direct")) throw Error("Unexpected media route");
      const url = new URL(item.url, location).href;
      if (convert) {
        stream = new Hls({
          startPosition: item.start_ms / 1000,
          ...(stall && { maxBufferLength: 12, maxMaxBufferLength: 12 }),
        });
        stream.loadSource(url);
        stream.attachMedia(video);
      } else video.src = url;
      receiver = new Receiver(
        plan,
        device,
        (reading) => socket.send(JSON.stringify({ type: "sync", reading })),
        () => {},
      );
      receiver.attach(
        { video, position: () => Math.round(video.currentTime * 1000), seek: (ms) => (video.currentTime = ms / 1000) },
        item.session,
        () => {},
      );
    };
    let pending = Promise.resolve();
    socket.onopen = () =>
      socket.send(
        JSON.stringify({ type: "hello", device, can: ["play", "pause", "seek", "stop"], synchronized: true }),
      );
    socket.onclose = () => {
      window.failed = true;
      reject(Error("Receiver disconnected"));
    };
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.type === "announced") resolve(message.id);
      if (message.type === "sync") pending = pending.then(() => sync(message.plan)).catch(() => (window.failed = true));
    };
  });

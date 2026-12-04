// A worker's timer, which a browser doesn't hold back in a tab in the
// background: Chrome's intensive throttling wakes a page's own timers once
// a minute after five minutes hidden, too seldom for a live session, which
// ends 20 s unheard. Told how often, it says so each time.
const scope = globalThis as unknown as {
  onmessage: ((event: MessageEvent<number>) => void) | null;
  postMessage: (message: null) => void;
};
let timer: ReturnType<typeof setInterval> | undefined;
scope.onmessage = (event) => {
  clearInterval(timer);
  timer = setInterval(() => scope.postMessage(null), event.data);
};

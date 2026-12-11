import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { forgetWorkerMessages, onWorkerMessage } from "./workerMessages";

let worker: EventTarget;
const send = (data: unknown) => worker.dispatchEvent(new MessageEvent("message", { data }));

beforeEach(() => {
  worker = new EventTarget();
  vi.spyOn(worker, "addEventListener");
  vi.spyOn(worker, "removeEventListener");
  Object.defineProperty(navigator, "serviceWorker", { configurable: true, value: worker });
});
afterEach(() => {
  forgetWorkerMessages();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(navigator, "serviceWorker");
});

describe("the service worker's messages", () => {
  it("go to those waiting for their type, through one listener", () => {
    const filed = vi.fn();
    const opened = vi.fn();
    const stopFiled = onWorkerMessage("filed", filed);
    const stopOpened = onWorkerMessage("open", opened);
    expect(worker.addEventListener).toHaveBeenCalledTimes(1);

    send({ type: "open", link: "/downloads" });
    send({ type: "other" });
    send("not a message");
    send(null);
    expect(opened).toHaveBeenCalledExactlyOnceWith({ type: "open", link: "/downloads" });
    expect(filed).not.toHaveBeenCalled();

    stopOpened();
    expect(worker.removeEventListener).not.toHaveBeenCalled();
    send({ type: "open" });
    send({ type: "filed" });
    expect(opened).toHaveBeenCalledTimes(1);
    expect(filed).toHaveBeenCalledTimes(1);

    stopFiled();
    expect(worker.removeEventListener).toHaveBeenCalledTimes(1);
  });

  it("go on to the others when one fails", () => {
    const reported = vi.fn();
    vi.stubGlobal("reportError", reported);
    const after = vi.fn();
    onWorkerMessage("filed", () => {
      throw new Error("no");
    });
    onWorkerMessage("filed", after);
    send({ type: "filed" });
    expect(after).toHaveBeenCalledTimes(1);
    expect(reported).toHaveBeenCalledTimes(1);
  });

  it("go on to the others when one fails, in a browser without reportError too", () => {
    vi.stubGlobal("reportError", undefined);
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const after = vi.fn();
    onWorkerMessage("filed", () => {
      throw new Error("no");
    });
    onWorkerMessage("filed", after);
    send({ type: "filed" });
    expect(after).toHaveBeenCalledTimes(1);
    expect(logged).toHaveBeenCalledTimes(1);
    logged.mockRestore();
  });

  it("does nothing where there's no worker", () => {
    Reflect.deleteProperty(navigator, "serviceWorker");
    const stop = onWorkerMessage("filed", vi.fn());
    expect(stop).not.toThrow();
  });
});

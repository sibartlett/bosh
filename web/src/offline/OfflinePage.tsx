// Opened offline (specs/web.md#the-installed-app): the service worker
// served the kept page because Bosh couldn't be had. The app is its
// Downloads page alone, empty until downloads come, under a line saying
// the server can't be reached; nothing else of the navigation. It asks the
// server again every few seconds, and once it answers says so, with
// Continue to the page asked for, rather than moving the person off this
// one.
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { retryEvery } from "../shell/serverReach";
import { EmptyState, Logo, ServerBar } from "../ui";
import { answerWithin, within } from "./keep";

/** Whether the server answers as Bosh: its own `/api/v1/server`, not a proxy's or a portal's. */
export async function reachable(ask: () => Promise<Response> = () => fetch("/api/v1/server", { cache: "no-store" })) {
  const answer = await within(ask(), answerWithin);
  if (!answer?.ok || !answer.headers.get("content-type")?.includes("json")) return false;
  try {
    const server = (await answer.json()) as { version?: unknown };
    return typeof server.version === "string";
  } catch {
    return false;
  }
}

export function OfflinePage(props: { ask?: () => Promise<boolean>; onGoOn?: () => void }) {
  const { t } = useTranslation("shell");
  const ask = props.ask ?? reachable;
  const [back, setBack] = useState(false);
  const [trying, setTrying] = useState(false);
  const tryNow = useCallback(async () => {
    setTrying(true);
    const answered = await ask();
    setTrying(false);
    if (answered) setBack(true);
  }, [ask]);
  useEffect(() => {
    if (back) return;
    void tryNow();
    const again = setInterval(() => void tryNow(), retryEvery);
    return () => clearInterval(again);
  }, [back, tryNow]);
  const goOn = props.onGoOn ?? (() => location.reload());

  return (
    <div className="min-h-dvh">
      <header className="flex items-center border-b border-line bg-sunken px-gutter py-4">
        <Logo label="Bosh" className="h-auto w-[100px]" />
      </header>
      {/* Always in the page, so what fills it is heard. */}
      <div role="status">
        <ServerBar state={back ? "back" : "unreached"} retrying={trying} onRetry={() => void tryNow()} onGoOn={goOn} />
      </div>
      <main id="content" className="mx-auto max-w-[60rem] px-gutter py-section">
        <EmptyState icon="disk" title={t("offline.empty")} level={1} />
      </main>
    </div>
  );
}

// The player of a download kept here, for the signed-in app and the offline
// one: its code, with its words, loads as one is first played, from the
// build the worker keeps when Bosh can't be reached.
import { Suspense, type ComponentProps } from "react";
import { useTranslation } from "react-i18next";
import { withWords } from "../i18n";
import { onDemand } from "../onDemand";
import { LoadBoundary } from "../ui";

const OfflinePlayer = onDemand(
  () => withWords(import("./OfflinePlayer"), ["downloads", "player"]),
  (m) => m.OfflinePlayer,
);

export function DownloadedPlayer(props: ComponentProps<typeof OfflinePlayer>) {
  const { t } = useTranslation("player");
  return (
    <LoadBoundary at={props.work} what={t("layer.what")}>
      <Suspense fallback={<section className="player" aria-busy="true" />}>
        <OfflinePlayer {...props} />
      </Suspense>
    </LoadBoundary>
  );
}

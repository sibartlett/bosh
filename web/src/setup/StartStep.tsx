// Setup's "How to start" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.start): start fresh with your
// folders, or bring a Plex server over, which puts Your Plex server in
// Libraries' place.
import { useTranslation } from "react-i18next";
import { Panel, Title } from "../signin/Door";
import { Icon, type IconName } from "../ui";
import { plexPath } from "./progress";
import { type StepProps } from "./SetupPage";

export function StartStep(props: StepProps) {
  const { t } = useTranslation("setup");
  const plex = plexPath(props.progress);
  const chosen = props.progress.done.includes("start");
  return (
    <Panel>
      <Title>{t("start.title")}</Title>
      {props.notice}
      <div className="mt-8 grid gap-3">
        <Choice
          icon="folder"
          name={t("start.fresh")}
          about={t("start.freshLine")}
          current={chosen && !plex}
          onClick={() => props.choose(false)}
        />
        <Choice
          icon="move"
          name={t("start.plex")}
          about={t("start.plexLine")}
          current={chosen && plex}
          onClick={() => props.choose(true)}
        />
      </div>
      <button
        type="button"
        className="mt-6 cursor-pointer py-2 text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent max-wide:w-full max-wide:text-center pointer-coarse:min-h-[44px]"
        onClick={props.skip}
      >
        {t("skipForNow")}
      </button>
    </Panel>
  );
}

function Choice(props: { icon: IconName; name: string; about: string; current: boolean; onClick: () => void }) {
  const { t } = useTranslation("setup");
  return (
    <button
      type="button"
      onClick={props.onClick}
      className="flex w-full cursor-pointer items-start gap-4 rounded-lg border border-line-control bg-raised p-5 text-left text-ink hover:bg-well"
    >
      <span className="grid size-12 shrink-0 place-items-center rounded-md bg-tint-soft text-primary-soft">
        <Icon name={props.icon} className="size-6" />
      </span>
      <span className="grid gap-1">
        <span className="flex flex-wrap items-center gap-2 text-md leading-snug font-semibold">
          {props.name}
          {props.current && (
            <span className="rounded-full bg-tint px-2 py-0.5 text-xs font-semibold text-primary-strong">
              {t("start.chosen")}
            </span>
          )}
        </span>
        <span className="text-base text-ink-soft">{props.about}</span>
      </span>
    </button>
  );
}

// "Choose your own password" (accounts.md#passwords): an administrator set
// this account's password, so the person chooses one only they know before
// anything else; the server refuses everything else until they do. With
// the one they were given, through the account's own password change.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { api, call, Failure, tryAgainIn, type Me } from "../api";
import { Rules } from "../setup/FirstAccount";
import { Button, Field, Notice, useErrorFocus, WindowTitle } from "../ui";
import { Door, Lede, Panel, Title } from "./Door";
import { landing } from "../account/quickConnectLink";
import { meQuery, picksQuery } from "./session";

type Problems = { current?: string; new?: string };

export function ChoosePasswordPage({ me }: { me: Me }) {
  const { t } = useTranslation(["signin", "setup"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [problems, setProblems] = useState<Problems>({});
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  /** Refused with a field to go to, drawn in error with this. */
  const [refused, setRefused] = useState<Failure | null>(null);
  const rulesId = useId();
  const name = me.account.name;
  const change = useMutation({
    mutationFn: (body: { current: string; new: string }) =>
      call(api.POST("/api/v1/account/password", { body: { ...body, sign_out_elsewhere: true } })),
    onSuccess: async () => {
      // In, as anyone signing in is: "Who's watching?" when there's a choice.
      const picks = await client.fetchQuery({ ...picksQuery, staleTime: 0 }).catch(() => []);
      await client.invalidateQueries({ queryKey: meQuery.queryKey });
      navigate(picks.length > 1 ? "/profiles" : landing(), { replace: true });
    },
    onError: (error, body) => {
      if (!(error instanceof Failure) || error.status !== 422) return;
      // The new one refused says so for its field; else the given one was wrong.
      const why = error.fields.password ?? error.fields.new;
      if (why) {
        setTurnedDown(body.new);
        setProblems({ new: why });
      } else setProblems({ current: error.message });
      setRefused(error);
    },
  });
  const [form, toError] = useErrorFocus({ error: refused, isPending: change.isPending });
  const failure = change.error instanceof Failure ? change.error : null;
  const said =
    change.error && !(failure?.status === 422)
      ? failure?.status === 429 && failure.retryAfter !== undefined
        ? t("setup:account.tooMany", { wait: tryAgainIn(failure.retryAfter) })
        : change.error.message
      : undefined;
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (change.isPending) return;
    const chars = [...next].length;
    const now: Problems = {
      current: current ? undefined : t("choose.enterGiven"),
      new: !next
        ? t("setup:account.choosePassword")
        : chars < 8
          ? t("setup:account.useAtLeast")
          : chars > 256
            ? t("setup:account.useAtMost")
            : next.trim().toLowerCase() === name.trim().toLowerCase()
              ? t("setup:account.notYourName")
              : next === current
                ? t("choose.notTheGiven")
                : next === turnedDown
                  ? t("setup:account.common")
                  : undefined,
    };
    setProblems(now);
    if (now.current || now.new) return toError();
    change.mutate({ current, new: next });
  };
  return (
    <Door screen="choose-password">
      <WindowTitle title={t("choose.pageTitle")} />
      <Panel>
        <Title>{t("choose.title")}</Title>
        <Lede>{t("choose.lede")}</Lede>
        <div role="alert" className={said ? "mt-6" : undefined}>
          {said && <Notice tone="problem" title={said} live={false} />}
        </div>
        <form
          ref={form}
          onSubmit={submit}
          noValidate
          aria-busy={change.isPending || undefined}
          className="mt-8 flex flex-col gap-5"
        >
          {/* For password managers: whose password this is. */}
          <input type="text" name="username" autoComplete="username" value={name} readOnly hidden />
          <Field
            label={t("choose.given")}
            name="current"
            type="password"
            autoComplete="current-password"
            value={current}
            readOnly={change.isPending}
            error={problems.current}
            onChange={(event) => {
              setCurrent(event.target.value);
              setProblems((was) => ({ ...was, current: undefined }));
            }}
          />
          <div>
            <Field
              label={t("choose.new")}
              name="new"
              type="password"
              autoComplete="new-password"
              value={next}
              readOnly={change.isPending}
              error={problems.new}
              describedBy={rulesId}
              onChange={(event) => {
                setNext(event.target.value);
                setProblems((was) => ({ ...was, new: undefined }));
              }}
            />
            <Rules id={rulesId} password={next} name={name} turnedDown={turnedDown} />
          </div>
          <div className="mt-3">
            <Button
              type="submit"
              kind="primary"
              busy={change.isPending && t("choose.saving")}
              className="min-h-12 px-6 text-base max-wide:w-full"
            >
              {t("choose.save")}
            </Button>
          </div>
        </form>
      </Panel>
    </Door>
  );
}

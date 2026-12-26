// "Choose your own password" (accounts.md#passwords): an administrator set
// this account's password, so the person chooses one only they know before
// anything else; the server refuses everything else until they do. With
// the one they were given, through the account's own password change.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { startTransition, useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useNavigate } from "react-router";
import { answerLost, api, call, Failure, tryAgainIn, type Me } from "../api";
import { readPressed } from "../queries";
import { Rules } from "../setup/FirstAccount";
import { Button, Field, Notice, useErrorFocus, WindowTitle } from "../ui";
import { Door, Lede, Panel, Title } from "./Door";
import { goIn, meQuery, signedOut } from "./session";

type Problems = { current?: string; new?: string };

/** `onStay`: the page stays until it has gone in, though `me`, read again, may no longer ask for it. */
export function ChoosePasswordPage({ me, onStay }: { me: Me; onStay: (stays: boolean) => void }) {
  const { t } = useTranslation(["signin", "setup"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [problems, setProblems] = useState<Problems>({});
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const rulesId = useId();
  const name = me.account.name;
  // Changed, or sent and never answered: it may have been. What was sent stays as it is, for the next press.
  const [sent, setSent] = useState<"changed" | "lost" | null>(null);
  const change = useMutation({
    mutationFn: async (body: { current: string; new: string }) => {
      // Asked first where it may have been, as the password given may be good no more.
      const made =
        sent === "changed" ||
        (sent === "lost" && !(await readPressed(client, { ...meQuery, staleTime: 0 })).account.password_change_needed);
      // From before it's sent: `me` read as it's on its way may say it's changed.
      onStay(true);
      if (!made)
        await call(api.POST("/api/v1/account/password", { body: { ...body, sign_out_elsewhere: true } })).catch(
          (error: unknown) => {
            setSent(answerLost(error) ? "lost" : null);
            onStay(answerLost(error));
            throw error;
          },
        );
      setSent("changed");
      return goIn(client);
    },
    // In, as anyone signing in is: "Who's watching?" when there's a choice.
    onSuccess: (to) => {
      // Together, or the page they were going to first shows for a moment.
      startTransition(() => {
        void navigate(to, { replace: true });
        onStay(false);
      });
    },
    onError: (error, body) => {
      // The pages hear of it by their own read.
      if (signedOut(error)) void client.invalidateQueries({ queryKey: meQuery.queryKey });
      if (!(error instanceof Failure) || error.status !== 422) return;
      // The new one refused says so for its field; else the given one was wrong.
      const refused = error.fields.password ?? error.fields.new;
      if (refused) {
        setTurnedDown(body.new);
        setProblems({ new: refused });
      } else setProblems({ current: error.message });
    },
  });
  const [form, toError] = useErrorFocus(change);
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
            readOnly={change.isPending || sent !== null}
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
              readOnly={change.isPending || sent !== null}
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

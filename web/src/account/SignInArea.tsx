// Account → Sign-in, for the account's main profile: changing the
// password, which asks whether to sign out everywhere else (ticked), and
// the places of what later phases bring: two-step sign-in, passkeys and
// single sign-on.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure, type Me } from "../api";
import { asError, Section } from "../settings/common";
import { Button, cx, Field, Icon, Notice, Problem } from "../ui";
import { AccountHead, LaterBox, PhasePill } from "./parts";

export function SignInArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  return (
    <div className="flex flex-col gap-section">
      <AccountHead
        title={t("areas.sign-in.name")}
        line={
          <Trans
            ns="account"
            i18nKey="signIn.line"
            values={{ name: me.account.name }}
            components={{ name: <span className="font-mono" /> }}
          />
        }
      />
      <PasswordPart name={me.account.name} />
      <Section id="sign-in-two-step" title={t("signIn.twoStep")} badge={<PhasePill>{t("phase1d")}</PhasePill>}>
        <LaterBox>{t("signIn.twoStepLater")}</LaterBox>
      </Section>
      <Section id="sign-in-passkeys" title={t("signIn.passkeys")} badge={<PhasePill>{t("later")}</PhasePill>}>
        <LaterBox>{t("signIn.passkeysLater")}</LaterBox>
      </Section>
      <Section id="sign-in-sso" title={t("signIn.sso")} badge={<PhasePill>{t("phase1d")}</PhasePill>}>
        <LaterBox>{t("signIn.ssoLater")}</LaterBox>
      </Section>
    </div>
  );
}

type Problems = { current?: string; new?: string };

function PasswordPart({ name }: { name: string }) {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const form = useRef<HTMLFormElement>(null);
  const rulesId = useId();
  const outHint = useId();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [out, setOut] = useState(true);
  const [problems, setProblems] = useState<Problems>({});
  const [turnedDown, setTurnedDown] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const change = useMutation({
    mutationFn: (body: { current: string; new: string; sign_out_elsewhere: boolean }) => call(api.POST("/api/v1/account/password", { body })),
    onMutate: () => setDone(null),
    onSuccess: (_answer, body) => {
      setCurrent("");
      setNext("");
      setTurnedDown(null);
      setDone(body.sign_out_elsewhere ? t("signIn.changedOut") : t("signIn.changedStay"));
      void client.invalidateQueries({ queryKey: ["account"] });
      void client.invalidateQueries({ queryKey: ["me"] });
    },
    onError: (error, body) => {
      if (!(error instanceof Failure) || error.status !== 422) return;
      // The new one refused says so for its field; else the current one was wrong.
      const refused = error.fields.password;
      if (refused) {
        setTurnedDown(body.new);
        setProblems({ new: refused });
      } else setProblems({ current: error.message });
      requestAnimationFrame(() => form.current?.querySelector<HTMLInputElement>("[aria-invalid=true]")?.focus());
    },
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const chars = [...next].length;
    const now: Problems = {
      current: current ? undefined : t("signIn.enterCurrent"),
      new: !next
        ? t("signIn.enterNew")
        : chars < 8
          ? t("signIn.useAtLeast")
          : chars > 256
            ? t("signIn.useAtMost")
            : next.trim().toLowerCase() === name.trim().toLowerCase()
              ? t("signIn.notTheName")
              : undefined,
    };
    setProblems(now);
    if (now.current || now.new) {
      requestAnimationFrame(() => form.current?.querySelector<HTMLInputElement>("[aria-invalid=true]")?.focus());
      return;
    }
    change.mutate({ current, new: next, sign_out_elsewhere: out });
  };
  const other = change.error && !(change.error instanceof Failure && change.error.status === 422) ? change.error : null;
  return (
    <Section id="sign-in-password" title={t("signIn.password")}>
      <form ref={form} noValidate onSubmit={submit} className="flex max-w-[29rem] flex-col gap-4">
        <Field
          label={t("signIn.current")}
          type="password"
          name="current"
          autoComplete="current-password"
          value={current}
          error={problems.current}
          onChange={(event) => {
            setCurrent(event.target.value);
            if (problems.current) setProblems({ ...problems, current: undefined });
          }}
        />
        <div>
          <Field
            label={t("signIn.new")}
            type="password"
            name="new"
            autoComplete="new-password"
            value={next}
            error={problems.new}
            describedBy={rulesId}
            onChange={(event) => {
              setNext(event.target.value);
              if (problems.new) setProblems({ ...problems, new: undefined });
            }}
          />
          <Rules id={rulesId} password={next} name={name} turnedDown={turnedDown} />
        </div>
        <label className="flex cursor-pointer items-start gap-3 rounded-md bg-sunken px-4 py-3.5">
          <input
            type="checkbox"
            checked={out}
            onChange={(event) => setOut(event.target.checked)}
            aria-describedby={outHint}
            className="mt-0.5 size-5 shrink-0 accent-primary"
          />
          <span className="flex flex-col gap-0.5">
            <strong className="font-medium">{t("signIn.signOutElsewhere")}</strong>
            <small id={outHint} className="text-sm leading-snug text-ink-soft">
              {t("signIn.signOutElsewhereHint")}
            </small>
          </span>
        </label>
        <div role="status" className="empty:absolute">{done && <Notice tone="good" live={false} title={done} />}</div>
        {other && <Problem error={asError(other)} />}
        <div>
          <Button type="submit" kind="primary" busy={change.isPending && t("signIn.changing")}>
            {t("signIn.change")}
          </Button>
        </div>
      </form>
    </Section>
  );
}

type Mark = "met" | "failed" | "";

/** The password's rules, ticked off as it's typed; "common" only the server can say. */
function Rules(props: { id: string; password: string; name: string; turnedDown: string | null }) {
  const { t } = useTranslation("account");
  const chars = [...props.password].length;
  const length: Mark = !chars ? "" : chars > 256 ? "failed" : chars >= 8 ? "met" : "";
  const notName: Mark = !chars ? "" : props.name.trim() && props.password.trim().toLowerCase() === props.name.trim().toLowerCase() ? "failed" : "met";
  const common: Mark = props.password && props.password === props.turnedDown ? "failed" : "";
  return (
    <ul id={props.id} aria-label={t("signIn.rules.label")} className="mt-2 grid gap-1 text-sm text-muted">
      <Rule mark={length}>{chars > 256 ? t("signIn.rules.atMost") : t("signIn.rules.atLeast")}</Rule>
      <Rule mark={notName}>{t("signIn.rules.notName")}</Rule>
      <Rule mark={common}>{t("signIn.rules.notCommon")}</Rule>
    </ul>
  );
}

function Rule({ mark, children }: { mark: Mark; children: ReactNode }) {
  const { t } = useTranslation("account");
  return (
    <li className={cx("flex items-center gap-2", mark === "met" && "text-ink-soft", mark === "failed" && "font-medium text-danger")}>
      {mark === "met" ? (
        <Icon name="check" className="size-4 stroke-[2.2] text-accent" />
      ) : mark === "failed" ? (
        <Icon name="close" className="size-4 stroke-[2.2]" />
      ) : (
        <span className="grid size-4 place-items-center" aria-hidden="true">
          <span className="size-1.5 rounded-full border border-current" />
        </span>
      )}
      <span>
        <span className="sr-only">{mark === "met" ? `${t("signIn.rules.done")} ` : mark === "failed" ? `${t("signIn.rules.notYet")} ` : ""}</span>
        {children}
      </span>
    </li>
  );
}

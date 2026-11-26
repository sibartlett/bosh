import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { cx, Icon, Menu, menuItemClass, Problem } from "../ui";
import type { en } from "../locales/en";
import { applyTheme, storedTheme, themes, type Theme } from "./theme";

/** A profile's initial, for its avatar without a picture. */
export function initial(name: string): string {
  return [...name.trim()][0]?.toUpperCase() ?? "?";
}

type Role = keyof (typeof en)["common"]["roles"];

const avatar = "grid shrink-0 place-items-center rounded-full bg-tint-soft font-brand text-primary-strong";

/**
 * The user menu (DESIGN.md#menus-and-dialogs), always last in the top bar:
 * who you are, opening Account; Settings (on phones) and Appearance;
 * then Sign out.
 * Switching profiles comes with profiles (phase 1b).
 */
export function UserMenu({ me }: { me: Me }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const { t, i18n } = useTranslation(["shell", "common"]);
  const [open, setOpen] = useState(false);
  const [theme, setTheme] = useState<Theme>(storedTheme);
  const trigger = useRef<HTMLButtonElement>(null);
  const themeLabel = useId();
  const signOut = useMutation({
    mutationFn: () => call(api.POST("/api/v1/auth/sign-out")),
    onSuccess: () => {
      client.clear();
      navigate("/sign-in", { replace: true });
    },
  });
  const name = me.profile.name;
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        className={cx(avatar, "size-10 cursor-pointer text-lg hover:bg-tint")}
        aria-label={t("userMenuFor", { name })}
        title={name}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {initial(name)}
      </button>
      <Menu label={t("userMenu")} open={open} onClose={() => setOpen(false)} trigger={trigger} className="wide:top-full wide:right-0 wide:mt-2 wide:w-72">
        {/* Who you are: the whole row opens Account. */}
        <Link to="/account" onClick={() => setOpen(false)} className="flex items-center gap-3 rounded-md px-2 py-2 text-ink no-underline hover:bg-well">
          <span className={cx(avatar, "size-11 text-xl")} aria-hidden="true">
            {initial(name)}
          </span>
          <span className="flex min-w-0 flex-1 flex-col">
            <strong className="truncate font-semibold">
              <span className="sr-only">{t("accountOf")}</span>
              {name}
            </strong>
            <span className="text-sm text-muted">{i18n.exists(`common:roles.${me.profile.role}`) ? t(`common:roles.${me.profile.role as Role}`) : me.profile.role}</span>
          </span>
          <Icon name="right" className="size-5 shrink-0 text-muted" />
        </Link>
        <hr className="my-1 border-line" />
        <Link className={cx(menuItemClass, "wide:hidden")} to="/settings" onClick={() => setOpen(false)}>
          <Icon name="settings" className="size-5" />
          {t("settings")}
        </Link>
        <div className="flex min-h-11 items-center justify-between gap-3 px-3" role="radiogroup" aria-labelledby={themeLabel}>
          <span id={themeLabel} className="text-base">
            {t("appearance")}
          </span>
          <span className="flex rounded-md bg-well p-0.5">
            {themes.map(([value, icon]) => (
              <button
                key={value}
                type="button"
                role="radio"
                aria-checked={theme === value}
                aria-label={t(`common:themes.${value}`)}
                title={t(`common:themes.${value}`)}
                className="grid size-9 cursor-pointer place-items-center rounded-sm text-ink-soft aria-checked:border aria-checked:border-line-control aria-checked:bg-raised aria-checked:text-primary-strong aria-checked:shadow-xs"
                onClick={() => {
                  setTheme(value);
                  applyTheme(value);
                }}
              >
                <Icon name={icon} className="size-5" />
              </button>
            ))}
          </span>
        </div>
        <hr className="my-1 border-line" />
        <button type="button" className={menuItemClass} onClick={() => signOut.mutate()} disabled={signOut.isPending}>
          {signOut.isPending ? t("signingOut") : t("signOut")}
        </button>
        {signOut.error && <Problem error={signOut.error} />}
      </Menu>
    </div>
  );
}

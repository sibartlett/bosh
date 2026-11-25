import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState } from "react";
import { Link, useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { cx, Icon, Menu, menuItemClass, Problem, type IconName } from "../ui";
import { applyTheme, storedTheme, type Theme } from "./theme";

const roles: Record<string, string> = { owner: "Owner", admin: "Administrator", member: "Member" };

const themes: [Theme, string, IconName][] = [
  ["system", "System", "system"],
  ["light", "Light", "sun"],
  ["dark", "Dark", "moon"],
];

/** A profile's initial, for its avatar without a picture. */
export function initial(name: string): string {
  return [...name.trim()][0]?.toUpperCase() ?? "?";
}

const avatar = "grid shrink-0 place-items-center rounded-full bg-tint-soft font-brand text-primary-strong";

/**
 * The user menu (DESIGN.md#menus-and-dialogs), always last in the top bar:
 * who you are; Settings (on phones) and Appearance; then Sign out.
 * Switching profiles comes with profiles (phase 1b).
 */
export function UserMenu({ me }: { me: Me }) {
  const client = useQueryClient();
  const navigate = useNavigate();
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
        aria-label={`User menu for ${name}`}
        title={name}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {initial(name)}
      </button>
      <Menu label="User menu" open={open} onClose={() => setOpen(false)} trigger={trigger} className="wide:top-full wide:right-0 wide:mt-2 wide:w-72">
        <div className="flex items-center gap-3 px-2 py-2">
          <span className={cx(avatar, "size-11 text-xl")} aria-hidden="true">
            {initial(name)}
          </span>
          <span className="flex min-w-0 flex-col">
            <strong className="truncate font-semibold">{name}</strong>
            <span className="text-sm text-muted">{roles[me.profile.role] ?? me.profile.role}</span>
          </span>
        </div>
        <hr className="my-1 border-line" />
        <Link className={cx(menuItemClass, "wide:hidden")} to="/settings" onClick={() => setOpen(false)}>
          <Icon name="settings" className="size-5" />
          Settings
        </Link>
        <div className="flex min-h-11 items-center justify-between gap-3 px-3" role="radiogroup" aria-labelledby={themeLabel}>
          <span id={themeLabel} className="text-base">
            Appearance
          </span>
          <span className="flex rounded-md bg-well p-0.5">
            {themes.map(([value, label, icon]) => (
              <button
                key={value}
                type="button"
                role="radio"
                aria-checked={theme === value}
                aria-label={label}
                title={label}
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
          {signOut.isPending ? "Signing out…" : "Sign out"}
        </button>
        {signOut.error && <Problem error={signOut.error} />}
      </Menu>
    </div>
  );
}

import { useContext, useLayoutEffect, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useLocation, useMatch, useNavigate, useNavigationType, useSearchParams } from "react-router";
import { loadAhead } from "../ahead";
import { type Me } from "../api";
import { Icon } from "../ui";
import { leaveThen } from "../collections/leaving";
import { Attention } from "./Attention";
import { DeviceMenu } from "./DeviceMenu";
import { HeaderActions } from "./headerActions";
import { UserMenu } from "./UserMenu";

/** The search field's id, which `/` focuses. */
export const searchFieldId = "catalog-search";

/**
 * The top bar (DESIGN.md#the-shell): search on the left; the
 * notifications bell, casting and remote control, then the user
 * menu always last, on the right. Typing
 * searches as it goes, on the search page.
 */
export function TopBar({ me }: { me: Me }) {
  const headerActions = useContext(HeaderActions);
  const navigate = useNavigate();
  const { t } = useTranslation("shell");
  const onSearch = useMatch("/search");
  const [params] = useSearchParams();
  const asked = onSearch ? (params.get("q") ?? "") : "";
  const [typed, setTyped] = useState(asked);
  const location = useLocation();
  const action = useNavigationType();
  // Several keystrokes can arrive before the first navigation commits.
  // Push once, then replace even while the previous page is still drawn.
  const entering = useRef(false);
  useLayoutEffect(() => {
    entering.current = false;
    // An older echo of our own typing must never replace newer input.
    // Back and Forward restore the field even for entries we wrote.
    if (action === "POP" || !location.state?.searchField) setTyped(asked);
  }, [location, action, asked]);
  const go = (q: string, send = false) => {
    const replace = !!onSearch || entering.current;
    entering.current = true;
    navigate(q.trim() ? `/search?q=${encodeURIComponent(q)}` : "/search", {
      replace,
      state: { searchField: true, sent: send },
    });
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    leaveThen(() => go(typed, true));
  };
  return (
    <header
      data-tv="bar"
      className="sticky top-0 z-30 flex h-[52px] items-center gap-3 bg-paper px-gutter has-[[role=dialog]]:z-40 wide:h-[60px]"
    >
      {/* The field takes the bar's room up to its widest; the gap after it only what's left. */}
      <form role="search" onSubmit={submit} className="relative flex max-w-[34rem] flex-[999_1_0%] items-center">
        <Icon name="search" className="pointer-events-none absolute left-3 size-5 text-muted" />
        <input
          id={searchFieldId}
          type="search"
          aria-label={t("searchEverything")}
          placeholder={t("searchEverything")}
          autoComplete="off"
          aria-keyshortcuts="/"
          maxLength={200}
          value={typed}
          onFocus={() => loadAhead("search")}
          onChange={(e) => {
            const value = e.target.value;
            setTyped(value);
            leaveThen(
              () => go(value),
              () => setTyped(asked),
            );
          }}
          className="peer h-10 w-full rounded-full border border-line bg-sunken pr-4 pl-10 text-base text-ink placeholder:text-muted pointer-coarse:min-h-[44px] wide:pointer-fine:pr-10"
        />
        {/* On desktop, while empty: the key that brings focus here. A TV hides it (tv.css). */}
        <kbd
          aria-hidden="true"
          title={t("pressSlash")}
          className="pointer-events-none absolute right-3 hidden rounded-xs border border-line px-1.5 font-mono text-2xs text-muted peer-placeholder-shown:wide:pointer-fine:inline"
        >
          /
        </kbd>
      </form>
      <span className="flex-1" />
      {headerActions}
      {/* By profile, as the pages are: neither shows the next one what became of the last one's. */}
      <Attention key={`attention-${me.profile.id}`} me={me} />
      <DeviceMenu key={`devices-${me.profile.id}`} />
      <UserMenu me={me} />
    </header>
  );
}

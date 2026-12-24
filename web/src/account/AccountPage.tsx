import { NotificationsArea } from "./NotificationsArea";
// Account (DESIGN.md#settled-with-the-owner, mockups/web/account.js): the
// person's own pages, opened from Account in the user menu. Profile and
// Quick Connect for every profile, and Apps and devices (the account's for
// its main profile, a profile's own for another); the account's profiles,
// sign-in and sessions for its main profile. A side list of the areas
// beside the one open, or on phones the list as a page of its own, as
// Settings has. Loaded on demand.
import { useQuery } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, NavLink, Route, Routes, useLocation, useParams } from "react-router";
import type { Me } from "../api";
import { Announcer } from "../settings/common";
import { useAreaList } from "../shell/areaList";
import { buttonClass, cx, EmptyState, Icon, PHONE, useMediaQuery, usePageTitle } from "../ui";
import { EmailArea, VerifyEmail } from "./EmailArea";
import { keepEmailLink } from "./emailLink";
import { AppsArea } from "./AppsArea";
import { areasOf, groups, opens, picksQuery, roleName, type AreaId } from "./data";
import { ProfileArea } from "./ProfileArea";
import { ProfileEdit, ProfilesArea } from "./ProfilesArea";
import { QuickConnectArea } from "./QuickConnectArea";
import { SessionsArea } from "./SessionsArea";
import { SignInArea } from "./SignInArea";

export default function AccountPage({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const { hash } = useLocation();
  usePageTitle(t("title"));
  return (
    <Announcer>
      <Routes>
        <Route index element={<Index me={me} />} />
        {/* Its tab, when not Sees: the same page, so a tab's change is kept. */}
        <Route path="profiles/:id/:tab?" element={<ProfileById me={me} />} />
        {/* A direct link to the Appearance section of Profile. */}
        <Route
          path="profile/appearance"
          element={
            <Beside me={me} area="appearance">
              {body(me, "appearance")}
            </Beside>
          }
        />
        <Route
          path="email/verify"
          element={
            <Beside me={me} area={me.profile.main ? "email" : null}>
              {me.profile.main ? <VerifyEmail key={hash} me={me} /> : <VerifyElsewhere />}
            </Beside>
          }
        />
        <Route path=":area" element={<AreaById me={me} />} />
        <Route
          path="*"
          element={
            <Beside me={me} area={null}>
              <NothingHere />
            </Beside>
          }
        />
      </Routes>
    </Announcer>
  );
}

/** The areas, as a page of their own on phones; else Profile. */
function Index({ me }: { me: Me }) {
  // Phones list the areas as a page of their own.
  const onPhone = useMediaQuery(PHONE);
  const { t } = useTranslation("account");
  if (!onPhone) return <Navigate to="/account/profile" replace />;
  return (
    <div className="flex flex-col gap-section">
      <header className="flex flex-col gap-2">
        <h1 className="font-display text-heading">{t("title")}</h1>
        <p className="text-base text-ink-soft">{`${me.profile.name} · ${roleName(me.profile.role)}`}</p>
      </header>
      <Nav me={me} current={null} />
    </div>
  );
}

function AreaById({ me }: { me: Me }) {
  const { area } = useParams();
  if (area === "appearance") return <Navigate to="/account/profile/appearance" replace />;
  if (!opens(me, area)) {
    return (
      <Beside me={me} area={null}>
        <NothingHere />
      </Beside>
    );
  }
  return (
    <Beside me={me} area={area}>
      {body(me, area)}
    </Beside>
  );
}

function ProfileById({ me }: { me: Me }) {
  const { id, tab } = useParams();
  if (!me.profile.main || !id) {
    return (
      <Beside me={me} area={null}>
        <NothingHere />
      </Beside>
    );
  }
  return (
    <Beside me={me} area="profiles">
      <ProfileEdit me={me} id={id} tab={tab} />
    </Beside>
  );
}

function body(me: Me, area: AreaId): ReactNode {
  switch (area) {
    case "appearance":
    case "profile":
      return <ProfileArea me={me} />;
    case "profiles":
      return <ProfilesArea me={me} />;
    case "sign-in":
      return <SignInArea me={me} />;
    case "email":
      return <EmailArea me={me} />;
    case "sessions":
      return <SessionsArea />;
    case "apps":
      return <AppsArea me={me} />;
    case "notifications":
      return <NotificationsArea main={me.profile.main} />;
    case "quick-connect":
      return <QuickConnectArea me={me} />;
  }
}

/** The side list beside an area; on phones, the area alone. */
function Beside({ me, area, children }: { me: Me; area: AreaId | null; children: ReactNode }) {
  return (
    <div className="grid gap-section wide:grid-cols-[15rem_minmax(0,1fr)]">
      <div className="max-wide:hidden">
        <Nav me={me} current={area} compact />
      </div>
      {/* The first section under a page's head has no rule above it (the mock's .pb-section). */}
      <div
        className="min-w-0 [&>div>section:first-of-type]:border-t-0 [&>div>section:first-of-type]:pt-0"
        data-nav-rows=""
      >
        {children}
      </div>
    </div>
  );
}

function Nav({ me, current, compact }: { me: Me; current: AreaId | null; compact?: boolean }) {
  const { t } = useTranslation("account");
  const list = useAreaList();
  return (
    <nav ref={list} aria-label={t("title")} data-tv={compact ? "list" : undefined} className="flex flex-col gap-5">
      {groups
        .filter((group) => areasOf(me, group).length > 0)
        .map((group) => (
          <div key={group.id} className="flex flex-col gap-1">
            <p id={`account-group-${group.id}`} className="px-3 text-sm text-muted">
              {t(`groups.${group.id}`)}
            </p>
            <ul aria-labelledby={`account-group-${group.id}`} className="flex flex-col gap-0.5">
              {areasOf(me, group).map((id) => (
                <li key={id}>
                  <NavLink
                    to={id === "appearance" ? "/account/profile/appearance" : `/account/${id}`}
                    end={id === "profile"}
                    aria-current={id === current ? "page" : undefined}
                    className={cx(
                      "flex min-h-11 items-center gap-3 rounded-md px-3 py-2 text-md no-underline",
                      id === current ? "bg-tint font-semibold text-primary-strong" : "text-ink hover:bg-well",
                    )}
                  >
                    <span className="flex min-w-0 flex-1 flex-col">
                      <span>{id === "appearance" ? t("look.title") : t(`areas.${id}.name`)}</span>
                      {!compact && (
                        <span className="text-sm font-normal text-muted">
                          {id === "appearance" ? t("look.line") : t(`areas.${id}.line`)}
                        </span>
                      )}
                    </span>
                    {!compact && <Icon name="right" className="size-5 text-muted" />}
                  </NavLink>
                </li>
              ))}
            </ul>
          </div>
        ))}
      {!me.profile.main && <OwnedBy />}
    </nav>
  );
}

/** For a profile that isn't the main one: who looks after the rest. */
function OwnedBy() {
  const { t } = useTranslation("account");
  const picks = useQuery(picksQuery);
  const main = picks.data?.find((p) => p.main);
  return (
    <p className="max-w-[30ch] px-3 text-sm text-muted">
      {main ? t("ownedBy", { name: main.name }) : t("ownedByMain")}
    </p>
  );
}

/** A verification link opened by a profile that isn't the main one: the link is kept while they switch. */
function VerifyElsewhere() {
  const { t } = useTranslation("account");
  const { hash } = useLocation();
  const picks = useQuery(picksQuery);
  const main = picks.data?.find((p) => p.main);
  return (
    <EmptyState
      level={1}
      icon="lock"
      title={t("email.verify")}
      action={
        <Link to="/profiles" onClick={() => keepEmailLink(hash)} className={buttonClass("primary")}>
          {t("email.switch")}
        </Link>
      }
    >
      {main ? t("email.elsewhere", { name: main.name }) : t("email.elsewhereMain")}
    </EmptyState>
  );
}

/** An Account page this profile can't open, or that isn't there: said alike. */
function NothingHere() {
  const { t } = useTranslation("account");
  usePageTitle(t("nothingHere"));
  return (
    <EmptyState
      level={1}
      icon="search"
      title={t("nothingHere")}
      action={
        <Link to="/account/profile" className={buttonClass("primary")}>
          {t("goToProfile")}
        </Link>
      }
    >
      {t("nothingHereLine")}
    </EmptyState>
  );
}

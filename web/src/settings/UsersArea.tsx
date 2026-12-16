// Settings → Users (specs/accounts.md, DESIGN.md#the-account-list): the
// accounts and their profiles, one account's page, a profile's role and
// limits, invitations, how people sign in, and the area's own settings. The pages are in
// web/src/users; this routes to them.
import { Navigate, Route, Routes, useParams } from "react-router";
import type { Me } from "../api";
import { AccountPage } from "../users/AccountPage";
import { AccountsPage } from "../users/AccountsPage";
import { InvitationsPage, NewInvitation } from "../users/Invitations";
import { ProfilePage } from "../users/ProfilePage";
import { HomeNetwork } from "../users/HomeNetwork";
import { SignInTab } from "../users/SignInTab";
import { ProviderPage } from "../sso/ProviderForm";

export function UsersArea({ me }: { me: Me }) {
  return (
    <Routes>
      <Route index element={<AccountsPage me={me} />} />
      <Route path="invitations" element={<InvitationsPage me={me} />} />
      <Route path="invitations/new" element={<NewInvitation me={me} />} />
      <Route path="sign-in" element={<SignInTab me={me} />} />
      <Route path="home" element={<HomeNetwork me={me} />} />
      <Route path="sign-in/provider" element={<ProviderPage me={me} />} />
      <Route path="a/:account" element={<OneAccount me={me} />} />
      {/* Its tab, when not Sees: the same page, so a tab's change is kept. */}
      <Route path="a/:account/:profile/:tab?" element={<OneProfile me={me} />} />
      <Route path="*" element={<Navigate to="/settings/users" replace />} />
    </Routes>
  );
}

function OneAccount({ me }: { me: Me }) {
  const { account } = useParams();
  return <AccountPage key={account} me={me} id={account ?? ""} />;
}

function OneProfile({ me }: { me: Me }) {
  const { account, profile, tab } = useParams();
  return <ProfilePage key={profile} me={me} account={account ?? ""} profile={profile ?? ""} tab={tab} />;
}

// Settings → Users (specs/accounts.md, DESIGN.md#the-account-list): the
// accounts and their profiles, one account's page, a profile's role and
// limits, invitations, and the area's own settings. The pages are in
// web/src/users; this routes to them.
import { Navigate, Route, Routes, useParams } from "react-router";
import type { Me } from "../api";
import { AccountPage } from "../users/AccountPage";
import { AccountsPage } from "../users/AccountsPage";
import { InvitationsPage, NewInvitation } from "../users/Invitations";
import { ProfilePage } from "../users/ProfilePage";
import { SignInHome } from "../users/SignInHome";

export function UsersArea({ me }: { me: Me }) {
  return (
    <Routes>
      <Route index element={<AccountsPage me={me} />} />
      <Route path="invitations" element={<InvitationsPage me={me} />} />
      <Route path="invitations/new" element={<NewInvitation me={me} />} />
      <Route path="sign-in" element={<SignInHome me={me} />} />
      <Route path="a/:account" element={<OneAccount me={me} />} />
      <Route path="a/:account/:profile" element={<OneProfile me={me} />} />
      <Route path="*" element={<Navigate to="/settings/users" replace />} />
    </Routes>
  );
}

function OneAccount({ me }: { me: Me }) {
  const { account } = useParams();
  return <AccountPage key={account} me={me} id={account ?? ""} />;
}

function OneProfile({ me }: { me: Me }) {
  const { account, profile } = useParams();
  return <ProfilePage key={profile} me={me} account={account ?? ""} profile={profile ?? ""} />;
}

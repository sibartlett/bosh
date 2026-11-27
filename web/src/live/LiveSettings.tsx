// Settings → Live TV (DESIGN.md#settings--live-tv, specs/web.md#live-tv):
// Providers, Guides, Channels and Groups, with adding a provider, choosing
// what a large one brings in, and Schedules Direct's three steps.
import { Navigate, Route, Routes } from "react-router";
import { AddProvider } from "./AddProvider";
import { ChoosePage } from "./Choose";
import { ChannelsPage } from "./Channels";
import { GroupsPage } from "./Groups";
import { GuidesPage } from "./Guides";
import { ProvidersPage } from "./Providers";
import { SdPage } from "./SchedulesDirect";
import "./live.css";

export function LiveSettings() {
  return (
    <Routes>
      <Route index element={<ProvidersPage />} />
      <Route path="providers" element={<Navigate to="/settings/live-tv" replace />} />
      <Route path="providers/new/:kind?" element={<AddProvider />} />
      <Route path="providers/:id/choose" element={<ChoosePage />} />
      <Route path="guides" element={<GuidesPage />} />
      <Route path="guides/sd/:step?" element={<SdPage />} />
      <Route path="channels" element={<ChannelsPage />} />
      <Route path="groups" element={<GroupsPage />} />
      <Route path="*" element={<Navigate to="/settings/live-tv" replace />} />
    </Routes>
  );
}

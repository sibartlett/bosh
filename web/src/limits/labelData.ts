import { api, call } from "../api";

export { LABELS_AT_MOST, LABEL_AT_MOST, sameLabel, hasLabel } from "./labelNames";

/** The server's labels: for administrators and accounts' main profiles. */
export const labelsQuery = {
  queryKey: ["labels"],
  queryFn: () => call(api.GET("/api/v1/labels")),
};

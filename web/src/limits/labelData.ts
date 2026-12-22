import { api, call } from "../api";

/** The server's labels: for administrators and accounts' main profiles. */
export const labelsQuery = {
  queryKey: ["labels"],
  queryFn: () => call(api.GET("/api/v1/labels")),
};

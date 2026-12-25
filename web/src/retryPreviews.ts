import { useMutation, useMutationState } from "@tanstack/react-query";
import { api, call, Failure } from "./api";

/** Has seek previews that couldn't be made for a file tried again. */
export const retryPreviews = (file: string) =>
  call(
    api.POST("/api/v1/libraries/background/{kind}/failed/{file}/retry", {
      params: { path: { kind: "previews", file } },
    }),
  );

/** One file's tries: kept, so that what was said of several leaves out one tried by itself since. */
const TRIES = "retry-previews";

/**
 * Try again on one file. `about` is the failure as it stands (its state and when it ended): why it
 * couldn't be tried is said only of that one, not of what came of a try since.
 */
export function useRetryPreviews(
  file: string,
  about: string,
  on: { onSuccess: () => void; onError: (error: Error) => void },
) {
  const { mutate, variables, error, isPending } = useMutation({
    mutationKey: [TRIES, file],
    mutationFn: (_: string) => retryPreviews(file),
    gcTime: Infinity,
    ...on,
  });
  return { retry: () => mutate(about), error: variables === about ? error : null, isPending };
}

/** The files Try again on one by itself has tried, or found gone or made, and when. */
export const useTriedAlone = () =>
  useMutationState({
    filters: {
      mutationKey: [TRIES],
      predicate: ({ state }) =>
        state.status === "success" || (state.error instanceof Failure && state.error.status === 404),
    },
    select: (m) => ({ file: m.options.mutationKey?.[1], at: m.state.submittedAt }),
  });

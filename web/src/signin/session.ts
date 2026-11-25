// Who's signed in, and signing in: what sign-in, setup and the pages
// behind them share.
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, call, Failure, type Me } from "../api";

export const setupQuery = {
  queryKey: ["setup"],
  queryFn: () => call(api.GET("/api/v1/auth/setup")),
};

export const meQuery = {
  queryKey: ["me"],
  queryFn: () => call(api.GET("/api/v1/me")),
  retry: false,
};

/** What the server is (public): its name, once setup or Settings names it. */
export const serverQuery = {
  queryKey: ["server"],
  queryFn: () => call(api.GET("/api/v1/server")),
};

/** Whether `error` says the session is over (or there's none). */
export function signedOut(error: unknown): boolean {
  return error instanceof Failure && error.status === 401;
}

/** What the sign-in page is told when a session ended while it was in use. */
export type SignedOutState = { signedOut: string | true };

/** Sends a form's fields; once signed in, keeps who it is, then `done`. */
export function useSignIn<T>(send: (fields: T) => Promise<Me>, done: (me: Me) => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: send,
    onSuccess: (me) => {
      client.setQueryData(setupQuery.queryKey, { needed: false });
      client.setQueryData(meQuery.queryKey, me);
      done(me);
    },
  });
}

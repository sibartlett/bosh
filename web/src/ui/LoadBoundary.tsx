// A part of the client loaded on demand (Settings, the player) that may
// fail to come: a newer server no longer has the old page's pieces, or the
// network dropped. Rather than the whole page going blank, it says so,
// with Reload, which fetches the server's page as it is now.
import { Component, createContext, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Notice } from "./Notice";

/** Whether `error` is a part of the page that didn't come, rather than a fault in it. */
function notLoaded(error: unknown): boolean {
  const message = error instanceof Error ? error.message : "";
  return /dynamically imported module|Importing a module script failed|preload failed|MIME type/i.test(message);
}

/**
 * One showing of what's inside a `LoadBoundary`: another once it's mounted
 * again or its address changes. A part that failed in one is asked for
 * afresh in the next (onDemand.tsx).
 */
export const Visit = createContext<object>({});

export class LoadBoundary extends Component<
  /** `at`: the address. A failure is left behind on moving to another, without drawing what works again. */
  { what: string; at?: string; wrapFailure?: (notice: ReactNode) => ReactNode; children: ReactNode },
  { failed: "load" | "fault" | null; visit: object }
> {
  state: { failed: "load" | "fault" | null; visit: object } = { failed: null, visit: {} };

  static getDerivedStateFromError(error: unknown) {
    return { failed: notLoaded(error) ? "load" : "fault" };
  }

  componentDidUpdate(before: { at?: string }) {
    if (before.at !== this.props.at) this.setState({ failed: null, visit: {} });
  }

  render() {
    if (!this.state.failed) return <Visit value={this.state.visit}>{this.props.children}</Visit>;
    const notice = <Failed failed={this.state.failed} what={this.props.what} />;
    return this.props.wrapFailure ? this.props.wrapFailure(notice) : notice;
  }
}

/** What's said when the part didn't come, or failed: a function, to redraw in a new language. */
function Failed({ failed, what }: { failed: "load" | "fault"; what: string }) {
  const { t } = useTranslation("ui");
  return (
    <Notice
      tone="problem"
      alert
      title={failed === "fault" ? t("load.fault", { what }) : t("load.failed", { what })}
      action={
        <Button kind="secondary" icon="refresh" onClick={() => globalThis.location.reload()}>
          {t("load.reload")}
        </Button>
      }
    >
      {failed === "fault" ? t("load.faultHint") : t("load.failedHint")}
    </Notice>
  );
}

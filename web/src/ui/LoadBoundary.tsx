// A part of the client loaded on demand (Settings, the player) that may
// fail to come: a newer server no longer has the old page's pieces, or the
// network dropped. Rather than the whole page going blank, it says so,
// with Reload, which fetches the server's page as it is now.
import { Component, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "./Button";
import { Notice } from "./Notice";

/** Whether `error` is a part of the page that didn't come, rather than a fault in it. */
function notLoaded(error: unknown): boolean {
  const message = error instanceof Error ? error.message : "";
  return /dynamically imported module|Importing a module script failed|Unable to preload CSS|MIME type/i.test(message);
}

export class LoadBoundary extends Component<
  /** `at`: the address. A failure is left behind on moving to another, without drawing what works again. */
  { what: string; at?: string; wrapFailure?: (notice: ReactNode) => ReactNode; children: ReactNode },
  { failed: "load" | "fault" | null }
> {
  state: { failed: "load" | "fault" | null } = { failed: null };

  static getDerivedStateFromError(error: unknown) {
    return { failed: notLoaded(error) ? "load" : "fault" };
  }

  componentDidUpdate(before: { at?: string }) {
    if (this.state.failed && before.at !== this.props.at) this.setState({ failed: null });
  }

  render() {
    if (!this.state.failed) return this.props.children;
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

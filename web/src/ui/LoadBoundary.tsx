// A part of the client loaded on demand (Settings, the player) that may
// fail to come: a newer server no longer has the old page's pieces, or the
// network dropped. Rather than the whole page going blank, it says so,
// with Reload, which fetches the server's page as it is now.
import { Component, type ReactNode } from "react";
import { Button } from "./Button";
import { Notice } from "./Notice";

/** Whether `error` is a part of the page that didn't come, rather than a fault in it. */
function notLoaded(error: unknown): boolean {
  const message = error instanceof Error ? error.message : "";
  return /dynamically imported module|Importing a module script failed|error loading dynamically imported module/i.test(message);
}

export class LoadBoundary extends Component<{ what: string; children: ReactNode }, { failed: "load" | "fault" | null }> {
  state: { failed: "load" | "fault" | null } = { failed: null };

  static getDerivedStateFromError(error: unknown) {
    return { failed: notLoaded(error) ? "load" : "fault" };
  }

  componentDidCatch(error: unknown) {
    // For whoever looks in the browser's console: what went wrong.
    console.error(`${this.props.what} failed:`, error);
  }

  render() {
    if (!this.state.failed) return this.props.children;
    if (this.state.failed === "fault") {
      return (
        <Notice
          tone="problem"
          alert
          title={`Something went wrong showing ${this.props.what}.`}
          action={
            <Button kind="secondary" icon="refresh" onClick={() => globalThis.location.reload()}>
              Reload
            </Button>
          }
        >
          The browser's console says what. If reloading doesn't help, the server's owner can report it.
        </Notice>
      );
    }
    return (
      <Notice
        tone="problem"
        alert
        title={`${this.props.what} couldn't load.`}
        action={
          <Button kind="secondary" icon="refresh" onClick={() => globalThis.location.reload()}>
            Reload
          </Button>
        }
      >
        The server may have been updated since this page opened. Reloading gets its pages as they are now.
      </Notice>
    );
  }
}

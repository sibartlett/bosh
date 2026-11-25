// A part of the client loaded on demand (Settings, the player) that may
// fail to come: a newer server no longer has the old page's pieces, or the
// network dropped. Rather than the whole page going blank, it says so,
// with Reload, which fetches the server's page as it is now.
import { Component, type ReactNode } from "react";
import { Button } from "./Button";
import { Notice } from "./Notice";

export class LoadBoundary extends Component<{ what: string; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (!this.state.failed) return this.props.children;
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

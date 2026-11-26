// From Pley's apps/desktop/src/i18next.d.ts (https://github.com/pley-media-server/pley,
// commit 63a0e7d90), Copyright (c) 2026 the Pley authors; AGPL-3.0-only.
// Changed for Bosh: the areas' namespaces, `common` by default.
//
// English's keys are the only keys, built in and loaded later alike: one
// missing or misspelled fails `tsc`.
import "i18next";
import type { Words } from "./locales/en";

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: "common";
    resources: Words;
    returnNull: false;
  }
}

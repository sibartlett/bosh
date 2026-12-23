import starlight from "@astrojs/starlight";
import { defineConfig } from "astro/config";

export default defineConfig({
  site: "https://bosh.media",
  output: "static",
  integrations: [
    starlight({
      title: "Bosh",
      favicon: "/assets/bosh-icon.svg",
      credits: false,
      pagefind: { index: { excludeSelectors: ["main footer"] } },
      customCss: ["./src/styles/docs.css"],
      components: {
        Header: "./src/components/docs/Header.astro",
        PageTitle: "./src/components/docs/PageTitle.astro",
        PageSidebar: "./src/components/docs/PageSidebar.astro",
      },
      sidebar: [
        { label: "All guides", link: "/docs/" },
        { label: "Watching Bosh", items: [{ autogenerate: { directory: "docs/using-bosh" } }] },
        {
          label: "Running Bosh",
          items: [
            { autogenerate: { directory: "docs/getting-started" } },
            { autogenerate: { directory: "docs/managing-your-household" } },
          ],
        },
        {
          label: "Managing your server",
          items: [{ autogenerate: { directory: "docs/managing-your-server" } }],
        },
        {
          label: "Integrations",
          items: [
            { autogenerate: { directory: "docs/integrations" } },
            "docs/managing-your-server/connect-radarr-and-sonarr",
          ],
        },
        { label: "Troubleshooting", items: [{ autogenerate: { directory: "docs/troubleshooting" } }] },
        { label: "Reference", items: [{ autogenerate: { directory: "docs/reference" } }] },
      ],
    }),
  ],
});

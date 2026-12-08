import { fileURLToPath } from "node:url";
import web from "../web/vite.config.ts";

const repository = fileURLToPath(new URL("..", import.meta.url));
const webModules = new URL("../web/node_modules/", import.meta.url);
const reactPackages = ["react", "react-dom"];

export default {
  base: "/demo/",
  plugins: web.plugins,
  build: web.build,
  resolve: {
    alias: reactPackages.map((name) => ({ find: name, replacement: fileURLToPath(new URL(name, webModules)) })),
  },
  server: { fs: { allow: [repository] } },
};

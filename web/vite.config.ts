import solid from "@solidjs/vite-plugin";
import tailwind from "@tailwindcss/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [solid(), tailwind()],
  resolve: { tsconfigPaths: true },
  build: { assetsDir: "web-assets" },
  publicDir: false,
  server: {
    fs: { allow: [".."] },
    proxy: Object.fromEntries(
      ["/api", "/users", "/account/logo", "/qr_code", "/service-worker", "/webmanifest", "/rails", "/cable", "^/rooms/\\d+/voice", "/assets"].map(path => [
        path, { target: "http://127.0.0.1:3089", xfwd: true, ws: path === "/cable" },
      ]),
    ),
  },
});

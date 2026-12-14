import preact from "@preact/preset-vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [preact()],
  server: { proxy: { "/api": "http://localhost:8000", "/share": "http://localhost:8000" } },
  build: { target: "es2022", sourcemap: false, cssCodeSplit: true },
});

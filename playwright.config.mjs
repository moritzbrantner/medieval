import { defineConfig } from "@playwright/test";

import { browserTestPort } from "./e2e/support/test-port.mjs";

const port = browserTestPort();
const baseURL = `http://127.0.0.1:${port}`;

export default defineConfig({
  testDir: "./e2e",
  timeout: 30_000,
  expect: { timeout: 5_000 },
  retries: 0,
  workers: 1,
  reporter: "line",
  use: {
    baseURL,
    headless: true,
    viewport: { width: 1280, height: 900 },
    launchOptions: {
      args: [
        "--enable-unsafe-webgpu",
        "--enable-features=Vulkan",
        "--use-angle=swiftshader",
      ],
    },
  },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
  webServer: {
    command: `python3 -m http.server ${port} --directory web --bind 127.0.0.1`,
    url: `${baseURL}/battle.html`,
    reuseExistingServer: false,
    timeout: 15_000,
  },
});

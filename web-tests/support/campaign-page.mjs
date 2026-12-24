import { readFile } from "node:fs/promises";

const root = new URL("../../web/", import.meta.url);
const modules = ["main.js", "battle-report.js", "court.js", "economy.js", "province.js"];

/** The campaign page's own scripts, joined. `diplomacy.js` has its own contract. */
export async function readCampaignPage() {
  const sources = await Promise.all(modules.map((name) => readFile(new URL(name, root), "utf8")));
  return sources.join("\n");
}

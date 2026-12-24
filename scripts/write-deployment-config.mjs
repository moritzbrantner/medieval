import { writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

/**
 * The script that tells the online battle page which setup service its deployment uses. The lobby
 * client resolves its routes from the root of the address, so only an origin is accepted.
 */
export function deploymentConfigSource(setupApi) {
  const url = URL.parse(setupApi ?? "");
  if (url?.protocol !== "https:" || url.href !== `${url.origin}/`) {
    throw new Error(`MEDIEVAL_SETUP_API must be an https:// origin such as https://setup.example, got ${JSON.stringify(setupApi)}.`);
  }
  return `window.__MEDIEVAL_MULTIPLAYER__ = ${JSON.stringify({ apiBase: url.origin })};\n`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const target = new URL("../web/deployment-config.js", import.meta.url);
  await writeFile(target, deploymentConfigSource(process.env.MEDIEVAL_SETUP_API));
}

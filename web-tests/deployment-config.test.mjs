import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import { runInNewContext } from "node:vm";

import { deploymentConfigSource } from "../scripts/write-deployment-config.mjs";

function configuredBy(source) {
  const window = {};
  runInNewContext(source, { window });
  return window.__MEDIEVAL_MULTIPLAYER__;
}

test("a deployment names its setup service, the repository names none", async () => {
  for (const address of ["https://setup.example", "https://setup.example/"]) {
    assert.equal(configuredBy(deploymentConfigSource(address)).apiBase, "https://setup.example");
  }
  const checkedIn = await readFile(new URL("../web/deployment-config.js", import.meta.url), "utf8");
  assert.equal(configuredBy(checkedIn), undefined);
});

test("an address the lobby client cannot use is refused", () => {
  for (const address of [
    undefined,
    "",
    "setup.example",
    "http://setup.example",
    "https://user:secret@setup.example",
    "https://setup.example/api",
    "https://setup.example/?token=1",
    "https://setup.example/#lobby",
  ]) {
    assert.throws(() => deploymentConfigSource(address), /MEDIEVAL_SETUP_API must be an https:\/\/ origin/);
  }
});

test("the page reads the deployment settings before the online battle starts", async () => {
  const html = await readFile(new URL("../web/index.html", import.meta.url), "utf8");
  const config = html.indexOf('<script src="deployment-config.js">');
  assert.ok(config >= 0 && config < html.indexOf('src="online-battle.js"'));
});

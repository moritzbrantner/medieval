import assert from "node:assert/strict";
import test from "node:test";

import { browserTestPort } from "../e2e/support/test-port.mjs";

test("the browser suites use port 4173 unless MEDIEVAL_TEST_PORT names another", () => {
  assert.equal(browserTestPort({}), 4173);
  assert.equal(browserTestPort({ MEDIEVAL_TEST_PORT: "" }), 4173);
  assert.equal(browserTestPort({ MEDIEVAL_TEST_PORT: "5200" }), 5200);
});

test("an unusable MEDIEVAL_TEST_PORT is refused", () => {
  for (const value of ["0", "65536", "-1", "4173.5", "0x10", "http"]) {
    assert.throws(() => browserTestPort({ MEDIEVAL_TEST_PORT: value }), /MEDIEVAL_TEST_PORT must be a port/);
  }
});

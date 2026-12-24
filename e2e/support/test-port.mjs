const DEFAULT_TEST_PORT = 4173;

/**
 * The port the browser suites serve the game on. They start their own server and never reuse a
 * running one; `MEDIEVAL_TEST_PORT` moves it when another checkout holds the default.
 */
export function browserTestPort(env = process.env) {
  const value = env.MEDIEVAL_TEST_PORT;
  if (value === undefined || value === "") return DEFAULT_TEST_PORT;
  const port = Number(value);
  if (!/^\d+$/.test(value) || port < 1 || port > 65_535) {
    throw new Error(`MEDIEVAL_TEST_PORT must be a port from 1 to 65535, got ${JSON.stringify(value)}.`);
  }
  return port;
}

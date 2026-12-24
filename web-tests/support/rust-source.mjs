import { readdir, readFile } from "node:fs/promises";

const root = new URL("../../", import.meta.url);

/**
 * The sources of one Rust module: the given files plus every `.rs` file in the
 * given directories, joined. Contract tests search a module, not the file a
 * function happens to live in.
 */
export async function readRustModule(...paths) {
  const files = await Promise.all(paths.map(async (path) => {
    if (!path.endsWith("/")) return [path];
    const entries = await readdir(new URL(path, root), { recursive: true });
    return entries.filter((name) => name.endsWith(".rs")).sort().map((name) => `${path}${name}`);
  }));
  const sources = await Promise.all(files.flat().map((path) => readFile(new URL(path, root), "utf8")));
  return sources.join("\n");
}

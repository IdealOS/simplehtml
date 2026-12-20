// Draw each page in simplehtml-paint/tests/chromium/ (NAME.html) in headless
// Chrome, as the reference the painter's own drawing of it is compared with
// (simplehtml-paint/tests/chromium.rs): NAME.png, checked in, so the test
// needs no browser. A page's first line is a comment with its size,
// `<!-- 320x200 -->`; it should hold no text, as Chrome's fonts aren't the
// painter's.
//
//   node tools/paint-references.ts [PREFIX]
//
// CHROME names the browser if it isn't in the usual place.

import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { findChrome } from "./css-conformance.ts";

const DIR = join(dirname(fileURLToPath(import.meta.url)), "..", "simplehtml-paint", "tests", "chromium");

/** A page's size, from its first line. */
export function sizeOf(html: string): { w: number; h: number } {
  const m = /^<!--\s*(\d+)x(\d+)\s*-->/.exec(html);
  if (!m) throw new Error("a page starts with <!-- WIDTHxHEIGHT -->");
  const [w, h] = [Number(m[1]), Number(m[2])];
  if (w < 1 || h < 1 || w > 2000 || h > 2000) throw new Error("a size of 1 to 2000");
  return { w, h };
}

function render(chrome: string, html: string, out: string) {
  const { w, h } = sizeOf(html);
  const dir = mkdtempSync(join(tmpdir(), "paint-reference-"));
  try {
    const page = join(dir, "page.html");
    writeFileSync(page, html);
    // Every picture on a page is picture.png, as in the test.
    copyFileSync(join(DIR, "picture.png"), join(dir, "picture.png"));
    const r = spawnSync(
      chrome,
      [
        "--headless=new",
        "--disable-gpu",
        "--hide-scrollbars",
        "--force-color-profile=srgb",
        "--force-device-scale-factor=1",
        `--user-data-dir=${join(dir, "profile")}`,
        `--window-size=${w},${h}`,
        `--screenshot=${out}`,
        `file://${page}`,
      ],
      { encoding: "utf8" },
    );
    if (r.status !== 0 || !existsSync(out)) throw new Error(`Chrome failed on ${out}:\n${r.stderr}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const only = process.argv[2] ?? "";
  const chrome = findChrome();
  const names = readdirSync(DIR)
    .filter((f) => f.endsWith(".html") && f.startsWith(only))
    .map((f) => f.slice(0, -5));
  for (const name of names) {
    render(chrome, readFileSync(join(DIR, `${name}.html`), "utf8"), join(DIR, `${name}.png`));
  }
  console.log(`wrote ${names.length} references to ${DIR}`);
}

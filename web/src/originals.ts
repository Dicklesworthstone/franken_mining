import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import type { Page } from "playwright-core";
import { pairs } from "./review";

// DESIGN. Smoke and release checks share the same local-only source challenge.
export async function originals(page: Page) {
  const url = new URL(page.url());
  assert(url.protocol === "file:" || ["localhost", "127.0.0.1"].includes(url.hostname));
  const raw = resolve(import.meta.dir, "../../corpus_of_input_docs/downloaded");
  const sources = pairs();
  assert.equal(sources.length, 7);
  assert.equal(await page.locator(".pairs details").count(), sources.length);
  for (const [i, { book, filing, period }] of sources.entries()) {
    const row = page.locator(".pairs details").nth(i);
    const input = row.getByLabel(`Recheck ${period} locally`);
    const output = row.locator("output");
    const xlsx = resolve(raw, "mine_stats", book.file);
    const htm = resolve(raw, "partners", filing.file);
    const check = async (files: Parameters<typeof input.setInputFiles>[0], expected: RegExp) => {
      await input.setInputFiles(files);
      await output.filter({ hasText: /^(?!Checking).+/ }).waitFor({ timeout: 5000 });
      const result = await output.innerText();
      assert.match(result, expected, `${period} expected ${expected}, saw ${result}`);
    };
    await row.locator("summary").click();
    const agreement = /^Both hashes verified\. Barrick minus AngloGold Ashanti = 0 koz at 45% each\.$/;
    await check([htm, xlsx], agreement);
    if (i === 0) {
      await check([xlsx], /^Choose the two original files together\.$/);
      const bytes = readFileSync(xlsx);
      bytes[0] = bytes[0]! ^ 1;
      await check([
        { name: book.file, mimeType: "application/octet-stream", buffer: bytes },
        { name: filing.file, mimeType: "text/html", buffer: readFileSync(htm) },
      ], /^SHA-256 differs\. This revision cannot be compared\.$/);
      await check([xlsx, xlsx], /^File size differs\./);
      await check([xlsx, htm], agreement);
    }
    await row.locator("summary").click();
  }
}

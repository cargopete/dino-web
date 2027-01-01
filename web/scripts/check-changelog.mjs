// Exits non-zero unless web/changelog/bg.json has a note for the given release.
import { readFileSync } from "node:fs";

const version = process.argv[2];
const file = new URL("../changelog/bg.json", import.meta.url);
const bullets = JSON.parse(readFileSync(file, "utf8"))[version];
const ok = Array.isArray(bullets) && bullets.length >= 2 && bullets.length <= 4 && bullets.every((b) => typeof b === "string" && b.trim());
if (!ok) {
  console.error(`web/changelog/bg.json needs 2 to 4 bullets for ${version}.`);
  console.error("Add them, commit and release again, or release without a note: deploy/release.sh --silent");
  process.exit(1);
}

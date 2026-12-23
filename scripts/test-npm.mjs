// Packs npm/dist, installs it in an empty folder as a user would, and runs it.
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const dist = join(import.meta.dirname, "../npm/dist");
const platform = `snakewhile-${process.platform}-${process.arch}`;
const folder = mkdtempSync(join(tmpdir(), "snakewhile-npm-"));
const shell = process.platform === "win32";
const npm = (...args) => execFileSync("npm", args, { cwd: folder, encoding: "utf8", shell });

const pack = (name) => join(folder, JSON.parse(npm("pack", join(dist, name), "--json"))[0].filename);
const files = [pack("snakewhile"), pack(platform)];
writeFileSync(join(folder, "package.json"), "{}");
npm("install", "--no-audit", "--no-fund", "--omit=optional", ...files);

const launcher = join(folder, "node_modules/snakewhile/bin/snakewhile.js");
const run = (...args) => spawnSync(process.execPath, [launcher, ...args], { encoding: "utf8" });
assert.match(npm("exec", "--no", "--", "snakewhile", "--version"), /^snakewhile \d+\.\d+\.\d+/m);
assert.equal(run("--nope").status, 2);
assert.equal(run().status, 1);

rmSync(join(folder, "node_modules/@dlarroder", platform), { recursive: true });
const missing = run("--version");
assert.equal(missing.status, 1);
assert.match(missing.stderr, /has no build for/);
if (process.argv.includes("--keep")) {
	npm("install", "--no-audit", "--no-fund", "--omit=optional", ...files);
	console.log(folder);
} else rmSync(folder, { recursive: true });
console.log("npm package works");

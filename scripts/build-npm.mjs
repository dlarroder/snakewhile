// Usage: node scripts/build-npm.mjs launcher | <platform-arch> <program>
// Writes ready-to-publish packages to npm/dist. The version comes from Cargo.toml.
import { chmodSync, copyFileSync, cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const root = join(import.meta.dirname, "..");
const PLATFORMS = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64", "win32-x64"];
const version = /^version = "(.+)"$/m.exec(readFileSync(join(root, "Cargo.toml"), "utf8"))[1];
const github = "https://github.com/dlarroder/snakewhile";
const shared = {
	version,
	license: "MIT",
	homepage: `${github}#readme`,
	repository: { type: "git", url: `git+${github}.git` },
	bugs: `${github}/issues`,
};

function write(name, manifest, fill) {
	const folder = join(root, "npm/dist", basename(name));
	rmSync(folder, { recursive: true, force: true });
	mkdirSync(join(folder, "bin"), { recursive: true });
	fill(folder);
	copyFileSync(join(root, "LICENSE"), join(folder, "LICENSE"));
	writeFileSync(join(folder, "package.json"), `${JSON.stringify({ name, ...shared, ...manifest }, null, 2)}\n`);
	console.log(folder);
}

const [target, program] = process.argv.slice(2);
if (target === "launcher") {
	write(
		"snakewhile",
		{
			description: "Snake for your terminal, fed by what your coding agent is doing",
			keywords: ["snake", "game", "terminal", "cli", "claude-code", "ai-agent", "rust"],
			bin: { snakewhile: "bin/snakewhile.js" },
			files: ["bin"],
			engines: { node: ">=18" },
			optionalDependencies: Object.fromEntries(PLATFORMS.map((p) => [`@dlarroder/snakewhile-${p}`, version])),
		},
		(folder) => {
			cpSync(join(root, "npm/snakewhile/bin"), join(folder, "bin"), { recursive: true });
			copyFileSync(join(root, "README.md"), join(folder, "README.md"));
		},
	);
} else if (PLATFORMS.includes(target) && program) {
	const [os, cpu] = target.split("-");
	const file = os === "win32" ? "snakewhile.exe" : "snakewhile";
	write(
		`@dlarroder/snakewhile-${target}`,
		{ description: `The ${target} build of snakewhile`, os: [os], cpu: [cpu], files: ["bin"], preferUnplugged: true },
		(folder) => {
			copyFileSync(program, join(folder, "bin", file));
			chmodSync(join(folder, "bin", file), 0o755);
		},
	);
} else {
	console.error(`Usage: build-npm.mjs launcher | <${PLATFORMS.join("|")}> <program>`);
	process.exit(2);
}

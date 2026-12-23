#!/usr/bin/env node
"use strict";
const { spawn } = require("node:child_process");

const platform = `${process.platform}-${process.arch}`;
const file = process.platform === "win32" ? "snakewhile.exe" : "snakewhile";

let program;
try {
	program = require.resolve(`@dlarroder/snakewhile-${platform}/bin/${file}`);
} catch {
	console.error(
		`error: snakewhile has no build for ${platform}, or npm skipped it.\nTry installing again without --no-optional or --omit=optional.`,
	);
	process.exit(1);
}

const child = spawn(program, process.argv.slice(2), { stdio: "inherit" });
for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
	process.on(signal, () => child.kill(signal));
}
child.on("error", (error) => {
	console.error(`error: could not start snakewhile: ${error.message}`);
	process.exit(1);
});
child.on("exit", (code) => process.exit(code ?? 1));

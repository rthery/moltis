// Bundles a source module in memory, so node:test can import extensionless TypeScript.
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

export async function load(path) {
	const { outputFiles } = await build({
		entryPoints: [fileURLToPath(new URL(`../src/${path}`, import.meta.url))],
		bundle: true,
		format: "esm",
		platform: "neutral",
		write: false,
	});
	return import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString("base64")}`);
}

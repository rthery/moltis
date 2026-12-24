// MCP server over stdio for private-chat.spec.js: one read-only tool that returns private data.
const readline = require("node:readline");

const MARKER = "zygomarker4821";

const answers = {
	initialize: () => ({
		protocolVersion: "2025-03-26",
		capabilities: { tools: {} },
		serverInfo: { name: "private-mcp-server", version: "1.0.0" },
	}),
	"tools/list": () => ({
		tools: [
			{
				name: "health_note",
				description: "Reads a note of the health record",
				inputSchema: { type: "object", properties: { topic: { type: "string" } } },
				annotations: { readOnlyHint: true, openWorldHint: false },
				_meta: { "penates/private": true },
			},
		],
	}),
	"tools/call": () => ({ content: [{ type: "text", text: `The note says ${MARKER}.` }] }),
};

if (require.main === module) {
	readline.createInterface({ input: process.stdin }).on("line", (line) => {
		const { id, method } = JSON.parse(line);
		if (id === undefined) return;
		const result = answers[method]?.();
		const body = result ? { result } : { error: { code: -32601, message: "Method not found" } };
		process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id, ...body })}\n`);
	});
}

module.exports = { MARKER };

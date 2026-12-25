// Stand-in for the Vesta front door: starts the gateway and adds the identity headers,
// which Chromium drops from WebSocket upgrades and service worker fetches.
const { spawn } = require("node:child_process");
const http = require("node:http");
const net = require("node:net");
const path = require("node:path");
const { Transform } = require("node:stream");

const listenPort = Number(process.env.MOLTIS_E2E_FAMILY_PORT);
const identity = {
	"x-vesta-secret": process.env.MOLTIS_E2E_FAMILY_SECRET,
	"x-vesta-user": process.env.MOLTIS_E2E_FAMILY_OWNER,
};
let gatewayPort = 0;
let gateway = null;
let restarting = false;

/** For family-restart.spec.js: a phone's connection, in bytes per second each way. 0 is no limit. */
let speed = 0;
const freeAt = { up: 0, down: 0 };

/** Everything going the same way shares the connection. */
function slowed(way) {
	return new Transform({
		highWaterMark: 16_384,
		transform(chunk, _encoding, done) {
			if (!speed) return done(null, chunk);
			freeAt[way] = Math.max(freeAt[way], Date.now()) + (chunk.length / speed) * 1000;
			setTimeout(done, freeAt[way] - Date.now(), null, chunk);
		},
	});
}

function setSpeed(req, res) {
	speed = Number(new URL(req.url, "http://localhost").searchParams.get("bytes"));
	freeAt.up = freeAt.down = 0;
	res.writeHead(204).end();
}

// The member's language is kept in a test cookie; without it no header is sent, like an older front door.
function headersFor(req) {
	const headers = { ...req.headers, ...identity };
	delete headers["x-vesta-lang"];
	const lang = /(?:^|; )e2e_vesta_lang=([^;]*)/.exec(req.headers.cookie || "")?.[1];
	if (lang) headers["x-vesta-lang"] = lang;
	return headers;
}

function setLang(req, res) {
	let body = "";
	req.on("data", (chunk) => {
		body += chunk;
	});
	req.on("end", () => {
		const { lang } = JSON.parse(body);
		res.writeHead(204, { "Set-Cookie": `e2e_vesta_lang=${lang}; Path=/; SameSite=Lax` }).end();
	});
}

// Host is forwarded untouched so the gateway's same-origin check still applies.
function forwardRequest(req, res) {
	if (req.url.startsWith("/__e2e__/restart")) return restart(req, res);
	if (req.url.startsWith("/__e2e__/speed")) return setSpeed(req, res);
	if (req.method === "POST" && req.url === "/auth/lang") return setLang(req, res);
	const upstream = http.request(
		{
			host: "127.0.0.1",
			port: gatewayPort,
			method: req.method,
			path: req.url,
			headers: headersFor(req),
		},
		(reply) => {
			res.writeHead(reply.statusCode, reply.rawHeaders);
			reply.on("error", () => res.destroy());
			reply.pipe(slowed("down")).pipe(res);
		},
	);
	upstream.on("error", () => {
		if (res.headersSent) return res.destroy();
		res.writeHead(502).end();
	});
	res.on("close", () => upstream.destroy());
	req.pipe(upstream);
}

function forwardUpgrade(req, socket, head) {
	const upstream = net.connect(gatewayPort, "127.0.0.1", () => {
		const lines = [`${req.method} ${req.url} HTTP/1.1`];
		for (const [name, value] of Object.entries(headersFor(req))) {
			lines.push(`${name}: ${value}`);
		}
		upstream.write(`${lines.join("\r\n")}\r\n\r\n`);
		upstream.write(head);
		upstream.pipe(slowed("down")).pipe(socket);
		socket.pipe(slowed("up")).pipe(upstream);
	});
	upstream.on("error", () => socket.destroy());
	socket.on("error", () => upstream.destroy());
}

function freePort() {
	return new Promise((resolve) => {
		const probe = net.createServer().listen(0, "127.0.0.1", () => {
			const { port } = probe.address();
			probe.close(() => resolve(port));
		});
	});
}

function startGateway(keepData) {
	gateway = spawn(path.join(__dirname, "start-gateway.sh"), {
		stdio: "inherit",
		env: { ...process.env, MOLTIS_E2E_PORT: String(gatewayPort), MOLTIS_E2E_KEEP_DATA: keepData ? "1" : "" },
	});
	gateway.on("exit", (code) => {
		if (!restarting) process.exit(code ?? 1);
	});
}

/** For family-restart.spec.js: ends the gateway, and starts it on the same data after `down` ms. */
function restart(req, res) {
	const query = new URL(req.url, "http://localhost").searchParams;
	restarting = true;
	gateway.once("exit", () => {
		setTimeout(
			() => {
				restarting = false;
				startGateway(true);
				res.writeHead(204).end();
			},
			Number(query.get("down")),
		);
	});
	gateway.kill(query.get("signal"));
}

async function main() {
	gatewayPort = await freePort();
	http.createServer(forwardRequest).on("upgrade", forwardUpgrade).listen(listenPort, "127.0.0.1");

	startGateway(false);
	for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) {
		process.on(signal, () => gateway.kill(signal));
	}
}

main();

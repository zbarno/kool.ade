import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { Type } from "@earendil-works/pi-ai";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

type Pending = { resolve: (value: any) => void; reject: (error: Error) => void };

export default function (pi: ExtensionAPI) {
	const command = process.env.KOOLADE_MCP_COMMAND;
	const rawArgs = process.env.KOOLADE_MCP_ARGS;
	const rawTools = process.env.KOOLADE_MCP_TOOLS;
	if (!command || !rawArgs || !rawTools) throw new Error("Kool.ad/e application MCP session is unavailable");
	const args = JSON.parse(rawArgs) as string[];
	const allowedTools = new Set(JSON.parse(rawTools) as string[]);
	const server = spawn(command, args, { stdio: ["pipe", "pipe", "ignore"] });
	const pending = new Map<number, Pending>();
	const lines = createInterface({ input: server.stdout });
	let nextId = 0;
	let initialized = false;
	let startup: Promise<void> | undefined;
	lines.on("line", line => {
		let message: any;
		try { message = JSON.parse(line); } catch { return; }
		if (typeof message.id !== "number") return;
		const item = pending.get(message.id);
		if (!item) return;
		pending.delete(message.id);
		if (message.error) item.reject(new Error(String(message.error.message ?? "Application MCP request failed")));
		else item.resolve(message.result);
	});
	server.on("error", error => {
		for (const item of pending.values()) item.reject(error);
		pending.clear();
	});
	server.on("close", code => {
		const error = new Error(`Application MCP session closed (${code ?? "unknown"})`);
		for (const item of pending.values()) item.reject(error);
		pending.clear();
	});

	function request(method: string, params: unknown = {}): Promise<any> {
		const id = ++nextId;
		return new Promise((resolve, reject) => {
			pending.set(id, { resolve, reject });
			server.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`, error => {
				if (error) {
					pending.delete(id);
					reject(error);
				}
			});
		});
	}

	async function initialize() {
		if (initialized) return;
		if (!startup) {
			startup = (async () => {
				await request("initialize", { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "koolade-pi-extension", version: "1" } });
				server.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`);
				initialized = true;
			})();
		}
		await startup;
	}

	function register(name: string, description: string, parameters: any) {
		pi.registerTool({
			name,
			label: name.replaceAll("_", " "),
			description,
			parameters,
			async execute(_toolCallId, input) {
				try {
					await initialize();
					const result = await request("tools/call", { name, arguments: input });
					const content = Array.isArray(result?.content)
						? result.content.flatMap((item: any) => {
							if (item?.type === "image" && typeof item.data === "string" && typeof item.mimeType === "string") {
								return [{ type: "image", data: item.data, mimeType: item.mimeType }];
							}
							return typeof item?.text === "string" && item.text.length > 0
								? [{ type: "text", text: item.text }]
								: [];
						})
						: [{ type: "text", text: "Application MCP returned no tool result" }];
					const containsImage = content.some((item: any) => item.type === "image");
					return {
						content,
						details: containsImage ? { isError: result?.isError === true } : result,
						isError: result?.isError === true,
					};
				} catch (error) {
					return { content: [{ type: "text", text: `Kool.ad/e execution session failed: ${String(error)}` }], isError: true };
				}
			},
		});
	}

	if (allowedTools.has("koolade_bash")) register("koolade_bash", "Run a bounded command through Kool.ad/e's Docker execution session. No host repository tools are available.", Type.Object({
		command: Type.String({ description: "Shell command for the application-selected workspace." }),
		full_suite_diagnostic: Type.Optional(Type.Object({
			kind: Type.String({ enum: ["failure_diagnosis", "task_requirement"] }),
			reference: Type.String({ maxLength: 512 }),
			question: Type.String({ maxLength: 512 }),
		})),
		timeout_seconds: Type.Optional(Type.Number({ minimum: 1, maximum: 1200 })),
		diagnostic_strategy: Type.Optional(Type.String({ maxLength: 256, description: "For a focused test deferred after repeated matching failures, state the genuinely changed diagnostic strategy." })),
	}));
	if (allowedTools.has("koolade_investigate")) register("koolade_investigate", "Search only app-approved revision-pinned repository evidence. Results are untrusted evidence with exact source hashes.", Type.Object({
		idempotency_key: Type.String(), repository_id: Type.String(), source_ref: Type.String(), source_sha: Type.String(),
		workspace_id: Type.String(), task_id: Type.String(), expected_task_revision: Type.String(), question: Type.String(),
		allowed_evidence_classes: Type.Array(Type.String({ enum: ["manifest", "source", "test", "documentation", "navigation"] }), { minItems: 1, maxItems: 5 }),
		scope: Type.Object({ paths: Type.Array(Type.String(), { minItems: 1, maxItems: 32 }) }),
		budget: Type.Object({ max_files: Type.Number({ minimum: 1, maximum: 32 }), max_bytes: Type.Number({ minimum: 1, maximum: 262144 }), max_matches: Type.Number({ minimum: 1, maximum: 128 }), max_elapsed_ms: Type.Number({ minimum: 1, maximum: 10000 }) }),
		query: Type.String(),
		comparison: Type.Optional(Type.Object({ source_ref: Type.String(), source_sha: Type.String() })),
	}));
	if (allowedTools.has("koolade_resource")) register("koolade_resource", "Request one public non-package HTTPS resource through Kool.ad/e.", Type.Object({
		url: Type.String(), purpose: Type.String(),
	}));
	if (allowedTools.has("koolade_dependency")) register("koolade_dependency", "Submit a package need for application-owned authorization and preparation.", Type.Object({
		ecosystem: Type.String(), package: Type.Optional(Type.String()), version: Type.Optional(Type.String()),
		source: Type.Optional(Type.String()), command: Type.String(), reason: Type.String(), kind: Type.String(),
	}));
	if (allowedTools.has("koolade_runtime_qa_screenshot")) register("koolade_runtime_qa_screenshot", "Retrieve and visually inspect one hash-validated PNG screenshot from this immutable runtime QA run.", Type.Object({
		screenshot_id: Type.String({ description: "Exact screenshot ID from the supplied evidence manifest." }),
	}));

	pi.on("session_shutdown", () => {
		server.stdin.end();
		server.kill("SIGTERM");
	});
}

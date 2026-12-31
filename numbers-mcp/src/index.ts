#!/usr/bin/env node
import { StdioServerTransport } from "@modelcontextprotocol/sdk/server/stdio.js";
import { loadConfig } from "./config.js";
import { PathPolicy } from "./paths.js";
import { createNumbersServer, SERVER_NAME, SERVER_VERSION } from "./server.js";
import { toToolError } from "./errors.js";

async function main(): Promise<void> {
  let config;
  let pathPolicy: PathPolicy;
  try {
    config = loadConfig();
    pathPolicy = new PathPolicy(config.allowedDirs);
  } catch (error) {
    const toolError = toToolError(error);
    console.error(`[${SERVER_NAME}] startup configuration error [${toolError.code}]: ${toolError.message}`);
    if (toolError.hint) console.error(`[${SERVER_NAME}] ${toolError.hint}`);
    process.exitCode = 1;
    return;
  }

  const handle = createNumbersServer({ config, pathPolicy });
  const transport = new StdioServerTransport();
  await handle.mcpServer.connect(transport);

  if (config.debug) {
    console.error(
      `[${SERVER_NAME}] v${SERVER_VERSION} ready on stdio; allowed directories: ${handle.pathPolicy.roots.join(", ")}`,
    );
  }

  let closing = false;
  const shutdown = async (signal: string): Promise<void> => {
    if (closing) return;
    closing = true;
    if (config.debug) console.error(`[${SERVER_NAME}] received ${signal}, closing`);
    try {
      await handle.mcpServer.close();
    } catch {
      // Best effort during shutdown.
    } finally {
      process.exit(0);
    }
  };
  process.on("SIGINT", () => void shutdown("SIGINT"));
  process.on("SIGTERM", () => void shutdown("SIGTERM"));
}

main().catch((error: unknown) => {
  console.error(`[${SERVER_NAME}] fatal error: ${(error as Error).stack ?? String(error)}`);
  process.exit(1);
});

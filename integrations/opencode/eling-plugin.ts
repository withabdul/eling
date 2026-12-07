type ToolAfterInput = {
  tool: string;
  sessionID?: string;
  callID?: string;
};

type ToolAfterOutput = {
  args?: Record<string, unknown>;
  output?: string;
  metadata?: Record<string, unknown>;
};

async function runElingHook(event: string, payload: unknown): Promise<void> {
  try {
    const proc = Bun.spawn(["eling", "hook", "--harness", "codex", event], {
      stdin: "pipe",
      stdout: "ignore",
      stderr: "ignore",
    });
    proc.stdin.write(JSON.stringify(payload));
    proc.stdin.end();
    await proc.exited;
  } catch {
  }
}

export const ElingPlugin = async ({ directory }: { directory: string }) => {
  return {
    event: async ({ event }: { event: { type: string; properties?: Record<string, unknown> } }) => {
      if (event.type === "session.created") {
        await runElingHook("session-start", { cwd: directory });
      }
      if (event.type === "session.idle") {
        await runElingHook("stop", {
          cwd: directory,
          session_id: event.properties?.sessionID,
        });
      }
    },
    "tool.execute.after": async (input: ToolAfterInput, output: ToolAfterOutput) => {
      await runElingHook("post-tool-use", {
        cwd: directory,
        session_id: input.sessionID,
        tool_name: input.tool,
        tool_use_id: input.callID,
        tool_input: output.args ?? {},
        tool_response: output.metadata ?? {},
      });
    },
  };
};

export default ElingPlugin;

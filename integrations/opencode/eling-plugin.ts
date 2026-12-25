type TextPart = {
  type: string;
  text?: string;
  synthetic?: boolean;
  ignored?: boolean;
};

type SessionMessage = {
  info: { id: string; role: string };
  parts: TextPart[];
};

type PluginInput = {
  directory: string;
  client: {
    session: {
      messages: (options: { path: { id: string } }) => Promise<{ data?: SessionMessage[] }>;
    };
  };
};

type SessionEvent = {
  type: string;
  properties?: { sessionID?: string };
};

type ToolAfterInput = {
  tool: string;
  sessionID: string;
  callID: string;
  args?: Record<string, unknown>;
};

type ToolAfterOutput = {
  output?: string;
  metadata?: Record<string, unknown>;
};

type HookOutput = {
  hookSpecificOutput?: { additionalContext?: string };
};

const HOOK_TIMEOUT_MS = 10_000;
const MAX_REMEMBERED_CONTEXTS = 200;

async function runElingHook(event: string, payload: unknown): Promise<HookOutput> {
  try {
    const proc = Bun.spawn(["eling", "hook", "--harness", "codex", event], {
      stdin: "pipe",
      stdout: "pipe",
      stderr: "ignore",
    });
    const timer = setTimeout(() => proc.kill(), HOOK_TIMEOUT_MS);
    try {
      proc.stdin.write(JSON.stringify(payload));
      proc.stdin.end();
      const stdout = await new Response(proc.stdout).text();
      await proc.exited;
      return stdout.trim() ? (JSON.parse(stdout) as HookOutput) : {};
    } finally {
      clearTimeout(timer);
    }
  } catch {
    return {};
  }
}

function visibleText(parts: TextPart[]): string {
  return parts
    .filter((part) => part.type === "text" && !part.synthetic && !part.ignored)
    .map((part) => part.text?.trim() ?? "")
    .filter(Boolean)
    .join("\n");
}

function lastTurn(messages: SessionMessage[]) {
  const start = messages.findLastIndex((message) => message.info.role === "user");
  if (start < 0) return [];
  return messages
    .slice(start)
    .map((message, offset) => ({
      role: message.info.role,
      content: visibleText(message.parts),
      turn_index: start + offset,
    }))
    .filter((turn) => turn.content);
}

export const ElingPlugin = async ({ directory, client }: PluginInput) => {
  const contexts = new Map<string, string>();

  const rememberContext = (messageID: string, context: string) => {
    contexts.set(messageID, context);
    if (contexts.size > MAX_REMEMBERED_CONTEXTS) {
      const oldest = contexts.keys().next().value;
      if (oldest) contexts.delete(oldest);
    }
  };

  const captureTurn = async (sessionID: string) => {
    const response = await client.session.messages({ path: { id: sessionID } }).catch(() => undefined);
    const turns = lastTurn(response?.data ?? []);
    if (turns.length === 0) return;
    await runElingHook("stop", { cwd: directory, session_id: sessionID, turns });
  };

  return {
    event: async ({ event }: { event: SessionEvent }) => {
      if (event.type === "session.created") {
        await runElingHook("session-start", { cwd: directory });
      }
      if (event.type === "session.idle" && event.properties?.sessionID) {
        await captureTurn(event.properties.sessionID);
      }
    },
    "chat.message": async (
      input: { sessionID: string },
      output: { message: { id: string }; parts: TextPart[] },
    ) => {
      const prompt = visibleText(output.parts);
      if (!prompt) return;
      const result = await runElingHook("pre-invocation", {
        cwd: directory,
        session_id: input.sessionID,
        prompt,
      });
      const context = result.hookSpecificOutput?.additionalContext;
      if (context) rememberContext(output.message.id, context);
    },
    "experimental.chat.messages.transform": async (
      _input: unknown,
      output: { messages: SessionMessage[] },
    ) => {
      for (const message of output.messages) {
        const context = contexts.get(message.info.id);
        const part = message.parts.find((item) => item.type === "text" && !item.synthetic);
        if (context && part) part.text = `${part.text ?? ""}\n\n${context}`;
      }
    },
    "tool.execute.after": async (input: ToolAfterInput, output: ToolAfterOutput) => {
      const exitCode = output.metadata?.exit;
      await runElingHook("post-tool-use", {
        cwd: directory,
        session_id: input.sessionID,
        tool_name: input.tool,
        tool_use_id: input.callID,
        tool_input: input.args ?? {},
        tool_response:
          typeof exitCode === "number" ? { exit_code: exitCode, output: output.output ?? "" } : {},
      });
    },
  };
};

export default ElingPlugin;

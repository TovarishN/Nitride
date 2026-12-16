import * as path from 'path';

/** What choosing the server depends on. */
export interface ServerInputs {
  /** The `<id>.server.path` setting. */
  serverPath: string;
  extensionPath: string;
  platform: string;
  program: string;
  arguments: string[];
  exists: (file: string) => boolean;
}

/** The server to start: the one in the settings, else the one inside the extension, else PATH's. */
export function serverCommand(inputs: ServerInputs): { command: string; args: string[] } {
  const configured = inputs.serverPath.trim();
  if (configured) return { command: configured, args: inputs.arguments };
  const file = inputs.platform === 'win32' ? `${inputs.program}.exe` : inputs.program;
  const bundled = path.join(inputs.extensionPath, 'server', file);
  return { command: inputs.exists(bundled) ? bundled : inputs.program, args: inputs.arguments };
}

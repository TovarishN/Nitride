import * as fs from 'fs';
import { ExtensionContext, window, workspace } from 'vscode';
import { LanguageClient } from 'vscode-languageclient/node';
import description from './description.json';
import { serverCommand } from './server';

let client: LanguageClient | undefined;

async function start(context: ExtensionContext): Promise<void> {
  const settings = workspace.getConfiguration(description.id);
  const server = serverCommand({
    serverPath: settings.get<string>('server.path') ?? '',
    extensionPath: context.extensionPath,
    platform: process.platform,
    program: description.program,
    arguments: description.arguments,
    exists: file => fs.existsSync(file),
  });
  client = new LanguageClient(description.id, description.name, server, {
    documentSelector: description.languages.map(language => ({ scheme: 'file', language })),
    initializationOptions: { languageVersion: settings.get<string>('languageVersion') },
  });
  try {
    await client.start();
  } catch (error) {
    client = undefined;
    void window.showErrorMessage(`Cannot start ${server.command}: ${String(error)}. Set ${description.id}.server.path to the server program.`);
  }
}

async function stop(): Promise<void> {
  const running = client;
  client = undefined;
  await running?.stop();
}

export async function activate(context: ExtensionContext): Promise<void> {
  // One change at a time: a restart waits for the one before it.
  let last = start(context);
  context.subscriptions.push(workspace.onDidChangeConfiguration(event => {
    if (event.affectsConfiguration(description.id)) last = last.then(stop).catch(() => undefined).then(() => start(context));
  }));
  await last;
}

export function deactivate(): Promise<void> {
  return stop();
}

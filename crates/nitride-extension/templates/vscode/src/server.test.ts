import * as assert from 'assert';
import * as path from 'path';
import { test } from 'node:test';
import { serverCommand, ServerInputs } from './server';

const inputs: ServerInputs = {
  serverPath: '',
  extensionPath: path.join('my extensions', 'language'),
  platform: 'linux',
  program: 'server-program',
  arguments: ['lsp'],
  exists: () => true,
};

test('the setting comes first, even with spaces in it', () => {
  assert.deepStrictEqual(serverCommand({ ...inputs, serverPath: '/my tools/server' }), { command: '/my tools/server', args: ['lsp'] });
});

test('then the server inside the extension', () => {
  const bundled = path.join('my extensions', 'language', 'server', 'server-program');
  assert.strictEqual(serverCommand(inputs).command, bundled);
  assert.strictEqual(serverCommand({ ...inputs, platform: 'win32' }).command, `${bundled}.exe`);
});

test('then the one on PATH', () => {
  assert.strictEqual(serverCommand({ ...inputs, serverPath: ' ', exists: () => false }).command, 'server-program');
});

const vscode = require('vscode');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');

async function until(check, label) {
  const end = Date.now() + 20000;
  while (Date.now() < end) {
    if (await check()) return;
    await new Promise(resolve => setTimeout(resolve, 50));
  }
  throw new Error('Timed out: ' + label);
}
async function replace(document, text) {
  const edit = new vscode.WorkspaceEdit();
  edit.replace(document.uri, new vscode.Range(document.positionAt(0), document.positionAt(document.getText().length)), text);
  assert(await vscode.workspace.applyEdit(edit));
}
exports.run = async function () {
  const report = { complete: false, checks: [], vscode_version: vscode.version };
  try {
    const root = vscode.workspace.workspaceFolders[0].uri.fsPath;
    const extension = vscode.extensions.getExtension('nitride.nitride');
    assert(extension);
    await extension.activate();
    const first = await vscode.workspace.openTextDocument(path.join(root, 'declarations.portable'));
    const second = await vscode.workspace.openTextDocument(path.join(root, 'main.portable'));
    const editor = await vscode.window.showTextDocument(second);
    const pos = new vscode.Position(0, 0);
    const definitions = () => vscode.commands.executeCommand('vscode.executeDefinitionProvider', second.uri, pos);
    const valid = async () => (await definitions())?.some(location =>
      (location.uri ?? location.targetUri).fsPath === first.uri.fsPath);
    await until(valid, 'cross-file definition');
    assert.deepEqual(vscode.languages.getDiagnostics(second.uri), []);
    const hovers = await vscode.commands.executeCommand('vscode.executeHoverProvider', second.uri, pos);
    assert(hovers.some(hover => hover.contents.some(value => String(value.value ?? value).includes('Scalar'))));
    await replace(second, 'x');
    await until(async () => (await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', second.uri, new vscode.Position(0, 1)))?.items.some(item => (item.label.label ?? item.label) === 'x'), 'completion');
    await replace(second, 'x * 7;');
    await replace(first, 'let y : Scalar = 6;');
    await until(() => vscode.languages.getDiagnostics(second.uri).some(d => d.message.includes('unresolved name x')), 'unsaved declaration');
    await replace(first, 'let x : Scalar = 6;');
    await until(valid, 'undo restores definition');
    report.checks.push('definition', 'hover', 'completion', 'unsaved diagnostics', 'restoration');
    report.complete = true;
  } catch (e) {
    report.error = String(e.stack ?? e);
    throw e;
  } finally {
    fs.writeFileSync(process.env.NITRIDE_ACCEPTANCE_RESULT, JSON.stringify(report,null,2));
  }
};

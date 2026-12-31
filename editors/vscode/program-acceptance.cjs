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
    await vscode.window.showTextDocument(second);
    const pos = new vscode.Position(0, 0);
    const definitions = () => vscode.commands.executeCommand('vscode.executeDefinitionProvider', second.uri, pos);
    const valid = async () => (await definitions())?.some(location =>
      (location.uri ?? location.targetUri).fsPath === first.uri.fsPath &&
      (location.range ?? location.targetSelectionRange).start.character === 4);
    const unresolved = () => vscode.languages.getDiagnostics(second.uri).some(d => d.message.includes('unresolved name x'));
    const restored = async () => (await valid()) && !unresolved();
    await until(valid, 'cross-file definition');
    assert.deepEqual(vscode.languages.getDiagnostics(second.uri), []);
    const hovers = await vscode.commands.executeCommand('vscode.executeHoverProvider', second.uri, pos);
    assert(hovers.some(hover => hover.contents.some(value => String(value.value ?? value).includes('Scalar'))));
    await until(async () => (await vscode.commands.executeCommand('vscode.executeInlayHintProvider', second.uri, new vscode.Range(0, 0, 0, 6)))?.some(hint => hint.label === '= 42'), 'grouped value hint');
    const rename = await vscode.commands.executeCommand('vscode.executeDocumentRenameProvider', second.uri, pos, 'total');
    assert(rename, 'whole-program rename edit');
    const fileEdits = new Map(rename.entries().map(([uri, edits]) => [uri.fsPath, edits]));
    for (const [file, start] of [[first.uri.fsPath, 4], [second.uri.fsPath, 0]]) {
      const edits = fileEdits.get(file);
      assert(edits?.some(edit => edit.newText === 'total' && edit.range.start.character === start));
    }
    report.checks.push('grouped hint', 'whole-program rename edit');
    await replace(second, 'x');
    await until(async () => (await vscode.commands.executeCommand('vscode.executeCompletionItemProvider', second.uri, new vscode.Position(0, 1)))?.items.some(item => (item.label.label ?? item.label) === 'x'), 'completion');
    await replace(second, 'x * 7;');
    const firstEditor = await vscode.window.showTextDocument(first);
    assert(await firstEditor.edit(edit => edit.replace(new vscode.Range(0, 4, 0, 5), 'y')));
    assert(first.isDirty);
    await until(unresolved, 'unsaved declaration');
    assert(!(await valid()), 'renamed declaration must not remain a target');
    await vscode.commands.executeCommand('undo');
    await until(restored, 'undo restores definition and diagnostics');
    assert(!first.isDirty);
    report.checks.push('definition', 'hover', 'completion', 'unsaved diagnostics', 'undo');
    await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
    await until(() => first.isClosed, 'declaration document closed');
    await vscode.window.showTextDocument(second);
    const declarationPath = first.uri.fsPath;
    fs.writeFileSync(declarationPath, 'let y : Scalar = 6;');
    await until(unresolved, 'closed dependency disk edit');
    assert(!(await valid()));
    fs.writeFileSync(declarationPath, 'let x : Scalar = 6; // no final newline');
    await until(restored, 'closed dependency restored');
    report.checks.push('closed dependency disk edit');
    const config = path.join(root, 'nitride.program.json');
    fs.writeFileSync(config, JSON.stringify({files: ['main.portable', 'declarations.portable']}));
    await until(unresolved, 'config reorder');
    assert(!(await valid()));
    fs.writeFileSync(config, JSON.stringify({files: ['declarations.portable', 'main.portable']}));
    await until(restored, 'config restore');
    report.checks.push('program reorder');
    report.complete = true;
  } catch (e) {
    report.error = String(e.stack ?? e);
    throw e;
  } finally {
    fs.writeFileSync(process.env.NITRIDE_ACCEPTANCE_RESULT, JSON.stringify(report,null,2));
  }
};

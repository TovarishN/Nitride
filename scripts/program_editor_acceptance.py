"""Run the multi-file check in a disposable VS Code extension host."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import tempfile
from editor_acceptance import ROOT, run_host

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--code', type=Path, required=True)
    parser.add_argument('--extension', type=Path, required=True,
                        help='built VS Code extension directory (bundled out/extension.js)')
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='nmp-') as name:
        root = Path(name)
        extension = root / 'extension'
        extension.mkdir()
        for name in ('package.json', 'language-configuration.json'):
            shutil.copy2(args.extension / name, extension / name)
        for name in ('out', 'syntaxes'):
            shutil.copytree(args.extension / name, extension / name)
        server = extension / 'server' / ('nitride.exe' if os.name == 'nt' else 'nitride')
        server.parent.mkdir()
        shutil.copy2(args.binary,server)
        workspace = root / 'workspace'
        shutil.copytree(ROOT / 'languages/portable', workspace / 'portable')
        (workspace / 'nitride.nproj').write_text('workspace { include portable; }')
        (workspace / 'nitride.program.json').write_text(json.dumps({'files':['declarations.portable','main.portable']}))
        (workspace / 'declarations.portable').write_text('let x : Scalar = 6; // no final newline')
        (workspace / 'main.portable').write_text('x * 7;')
        settings = root / 'user/User/settings.json'
        settings.parent.mkdir(parents=True)
        settings.write_text(json.dumps({'telemetry.telemetryLevel':'off','update.mode':'none','extensions.autoUpdate':False,'extensions.autoCheckUpdates':False}))
        target = root / 'result.json'
        env = os.environ.copy()
        env.pop('ELECTRON_RUN_AS_NODE',None)
        env['NITRIDE_ACCEPTANCE_RESULT'] = str(target)
        command = [str(args.code.resolve()),'--new-window','--wait','--user-data-dir',str(root/'user'),'--extensions-dir',str(root/'extensions'),
                   '--skip-welcome','--skip-release-notes','--disable-workspace-trust','--extensionDevelopmentPath='+str(extension),
                   '--extensionTestsPath='+str(ROOT/'editors/vscode/program-acceptance.cjs'),str(workspace)]
        report = {'complete':False,
                  'code':str(args.code.resolve()),
                  'extension_version':json.loads((extension / 'package.json').read_text())['version'],
                  'extension_sha256':hashlib.sha256((extension / 'out/extension.js').read_bytes()).hexdigest(),
                  'server_sha256':hashlib.sha256(server.read_bytes()).hexdigest(),
                  'harness_sha256':hashlib.sha256((ROOT/'editors/vscode/program-acceptance.cjs').read_bytes()).hexdigest()}
        try:
            log, status = run_host(command,env,timeout=90)
            if target.exists():
                report.update(json.loads(target.read_text()))
            report['host_exit'] = status
            report['log'] = log.decode(errors='replace')
            if not report['complete']:
                report['extension_logs'] = {str(p.relative_to(root/'user')):p.read_text(errors='replace')
                                            for p in (root/'user/logs').rglob('*.log')
                                            if 'output_logging' in str(p)}
        except Exception as e:
            report['error'] = str(e)
        finally:
            args.output.write_text(json.dumps(report,indent=2)+'\n')
        if not report['complete'] or report.get('host_exit') != 0:
            raise SystemExit(1)

if __name__ == '__main__':
    main()

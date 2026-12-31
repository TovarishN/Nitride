"""Run an executable with inherited stdio and report peak resident bytes.

wait4 provides per-child resource accounting on macOS and Linux without
requiring access to system-wide process statistics.
"""
import os
import subprocess
import sys

def main():
    process = subprocess.Popen(sys.argv[1:])
    _, status, usage = os.wait4(process.pid, 0)
    process.returncode = os.waitstatus_to_exitcode(status)
    scale = 1 if sys.platform == 'darwin' else 1024
    print(f'peak_rss_bytes={usage.ru_maxrss * scale}', file=sys.stderr, flush=True)
    return process.returncode if process.returncode >= 0 else 128 - process.returncode

if __name__ == '__main__':
    sys.exit(main())

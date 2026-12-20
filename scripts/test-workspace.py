#!/usr/bin/env python3
"""Run workspace tests in bounded batches and discard their executables."""
import json
from pathlib import Path
import subprocess
import sys

flags = sys.argv[1:]
metadata = json.loads(subprocess.check_output(
    ['cargo', 'metadata', '--locked', '--format-version=1', '--no-deps', *flags], text=True))
members = set(metadata['workspace_members'])
packages = [p for p in metadata['packages'] if p['id'] in members]
target_dir = Path(metadata['target_directory']).resolve()
tests = sorted({t['name'] for p in packages for t in p['targets']
                if 'test' in t['kind'] and t['test']})
if not tests:
    raise SystemExit('No integration test targets found')


def run_tests(*targets):
    command = ['cargo', 'test', '--locked', '--workspace', *flags,
               '--message-format=json-render-diagnostics', *targets]
    print('+', ' '.join(command), flush=True)
    artifacts = set()
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True, bufsize=1) as process:
        try:
            for line in process.stdout:
                try:
                    event = json.loads(line)
                except ValueError:
                    print(line, end='', flush=True)
                    continue
                if not isinstance(event, dict):
                    print(line, end='', flush=True)
                    continue
                if event.get('reason') == 'compiler-message':
                    message = event.get('message', {}).get('rendered')
                    if message:
                        print(message, end='', file=sys.stderr, flush=True)
                elif (event.get('reason') == 'compiler-artifact'
                      and event.get('package_id') in members
                      and event.get('profile', {}).get('test')
                      and event.get('executable')):
                    path = Path(event['executable']).resolve()
                    if not path.is_relative_to(target_dir):
                        raise RuntimeError(f'Test executable outside target directory: {path}')
                    artifacts.add(path)
                elif 'reason' not in event:
                    print(line, end='', flush=True)
            result = process.wait()
        finally:
            for path in artifacts:
                path.unlink(missing_ok=True)
    if result:
        raise subprocess.CalledProcessError(result, command)


subprocess.run(['cargo', 'build', '--locked', '--workspace', *flags, '--examples'], check=True)
run_tests('--lib', '--bins')
for i in range(0, len(tests), 12):
    run_tests(*(arg for name in tests[i:i + 12] for arg in ('--test', name)))
subprocess.run(['cargo', 'test', '--locked', '--workspace', *flags, '--doc'], check=True)

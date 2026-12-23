#!/usr/bin/env python3
import argparse
import json
import os
from pathlib import Path
import queue
import re
import shutil
import subprocess
import tarfile
import tempfile
import threading
import time
import urllib.error
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
TARGETS = {
    'x86_64-unknown-linux-gnu', 'aarch64-unknown-linux-gnu',
    'x86_64-apple-darwin', 'aarch64-apple-darwin', 'x86_64-pc-windows-msvc',
}


def run(*args):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, timeout=120).stdout.strip()


def check_cli(command, version, flavor):
    actual = run(*command, '--version')
    if actual != f'bigquery-emulator {version}':
        raise RuntimeError(f'unexpected version: {actual}')
    help_text = run(*command, '--help')
    if ('--grpc-port' in help_text) != (flavor == 'full'):
        raise RuntimeError(f'binary is not the {flavor} flavor')


def query(port):
    request = urllib.request.Request(
        f'http://127.0.0.1:{port}/bigquery/v2/projects/p/queries',
        data=b'{"query":"SELECT 1 AS x","useLegacySql":false}',
        headers={'Content-Type': 'application/json'}, method='POST')
    deadline = time.monotonic() + 30
    while True:
        try:
            with urllib.request.urlopen(request, timeout=2) as response:
                result = json.load(response)
            if (result['rows'][0]['f'][0]['v'] != '1'
                    or result['schema']['fields'][0]['type'] != 'INTEGER'):
                raise RuntimeError(f'unexpected query result: {result}')
            return
        except (urllib.error.URLError, OSError):
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.2)


def smoke_binary(binary, flavor):
    env = os.environ.copy()
    for name in ('BQ_EMULATOR_TOKEN', 'STORAGE_EMULATOR_HOST', 'RUST_LOG'):
        env.pop(name, None)
    args = [str(binary), '--port', '0', '--log-level', 'info']
    if flavor == 'full':
        args += ['--grpc-port', '0']
    process = subprocess.Popen(args, stderr=subprocess.PIPE, stdout=subprocess.DEVNULL, env=env, text=True)
    lines = queue.Queue()
    def read_stderr():
        for line in process.stderr:
            lines.put(line)
        lines.put(None)
    threading.Thread(target=read_stderr, daemon=True).start()
    try:
        deadline = time.monotonic() + 30
        while True:
            line = lines.get(timeout=max(0, deadline - time.monotonic()))
            if line is None:
                raise RuntimeError(f'server exited: {process.wait()}')
            if line.startswith('REST http://127.0.0.1:'):
                query(int(line.rsplit(':', 1)[1]))
                break
    finally:
        process.kill()
        process.wait(timeout=10)


def smoke_image(image, flavor, binary):
    args = ['docker', 'run', '-d', '-p', '127.0.0.1::9050', image]
    if flavor == 'full':
        args += ['--grpc-port', '0']
    container = run(*args)
    try:
        mapping = run('docker', 'port', container, '9050/tcp')
        query(int(mapping.rsplit(':', 1)[1]))
        run('docker', 'cp', f'{container}:/usr/local/bin/bigquery-emulator', str(binary))
    finally:
        run('docker', 'rm', '-f', container)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--version', default='')
    parser.add_argument('--verify', type=Path)
    parser.add_argument('--flavor', choices=['full', 'slim'])
    parser.add_argument('--target', choices=sorted(TARGETS))
    parser.add_argument('--output', type=Path)
    source = parser.add_mutually_exclusive_group()
    source.add_argument('--binary', type=Path)
    source.add_argument('--image')
    args = parser.parse_args()
    version = re.search(r'^version = "([^"]+)"', (ROOT / 'Cargo.toml').read_text(), re.M).group(1)
    if not re.fullmatch(r'[0-9A-Za-z.+-]+', version):
        raise ValueError('invalid package version')
    if args.version and args.version != f'v{version}':
        raise ValueError('release tag must match v followed by the Cargo.toml version')
    if args.verify:
        if any((args.flavor, args.target, args.output, args.binary, args.image)):
            parser.error('--verify cannot be combined with packaging arguments')
        expected = {
            f"bigquery-emulator-{version}-{target}-{flavor}.{'zip' if 'windows' in target else 'tar.gz'}"
            for target in TARGETS for flavor in ('full', 'slim')
        }
        docker = {
            f'bigquery-emulator-{version}-{target}-{flavor}-docker.tar'
            for target in TARGETS if 'linux' in target for flavor in ('full', 'slim')
        }
        actual = {entry.name for entry in args.verify.iterdir() if entry.is_file()}
        missing = (expected | docker) - actual
        unexpected = actual - expected - docker - {'SHA256SUMS'}
        if missing or unexpected:
            raise ValueError(f'archive names: missing={sorted(missing)}, unexpected={sorted(unexpected)}')
        print(version)
        return
    if not all((args.flavor, args.target, args.output)) or not (args.binary or args.image):
        parser.error('packaging requires --flavor, --target, --output and --binary or --image')
    if bool(args.image) != ('linux' in args.target):
        raise ValueError('Linux requires --image; other targets require --binary')
    args.output.mkdir(parents=True, exist_ok=True)
    stem = f'bigquery-emulator-{version}-{args.target}-{args.flavor}'
    windows = 'windows' in args.target
    name = 'bigquery-emulator.exe' if windows else 'bigquery-emulator'
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        binary = directory / name
        if args.image:
            command = ['docker', 'run', '--rm', '--entrypoint', '/usr/local/bin/bigquery-emulator', args.image]
            architecture = run('docker', 'image', 'inspect', '--format', '{{.Os}}/{{.Architecture}}', args.image)
            expected = 'linux/amd64' if args.target.startswith('x86_64-') else 'linux/arm64'
            if architecture != expected:
                raise RuntimeError(f'image architecture {architecture} does not match {args.target}')
            check_cli(command, version, args.flavor)
            smoke_image(args.image, args.flavor, binary)
        else:
            shutil.copyfile(args.binary, binary)
            binary.chmod(0o755)
            check_cli([str(binary)], version, args.flavor)
            smoke_binary(binary, args.flavor)
        binary.chmod(0o755)
        shutil.copyfile(ROOT / 'LICENSE', directory / 'LICENSE')
        if windows:
            archive = args.output / f'{stem}.zip'
            with zipfile.ZipFile(archive, 'w', compression=zipfile.ZIP_DEFLATED) as output:
                for entry in (binary, directory / 'LICENSE'):
                    output.write(entry, entry.name)
        else:
            archive = args.output / f'{stem}.tar.gz'
            with tarfile.open(archive, 'w:gz') as output:
                for entry in (binary, directory / 'LICENSE'):
                    output.add(entry, arcname=entry.name)
        if args.image:
            subprocess.run(['docker', 'save', '-o', str(args.output / f'{stem}-docker.tar'), args.image], check=True, timeout=300)
        print(archive)


if __name__ == '__main__':
    main()

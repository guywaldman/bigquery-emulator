#!/usr/bin/env python3
import hashlib
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parent.parent
directory = Path(sys.argv[1])
version = subprocess.check_output(
    [sys.executable, str(root / 'scripts/release.py'), '--verify', str(directory)], text=True
).strip()
installer = (root / 'scripts/install.sh').read_text()
if installer.count('@VERSION@') != 1:
    raise ValueError('installer must contain exactly one version placeholder')
(directory / 'install.sh').write_text(installer.replace('@VERSION@', version))

archives = sorted([*directory.glob('*.tar.gz'), *directory.glob('*.zip')])
checksums = {}
for path in [*archives, directory / 'install.sh']:
    with path.open('rb') as source:
        checksums[path.name] = hashlib.file_digest(source, 'sha256').hexdigest()
(directory / 'SHA256SUMS').write_text(''.join(f'{digest}  {name}\n' for name, digest in checksums.items()))

base = f'https://github.com/guywaldman/bigquery-emulator/releases/download/v{version}'
def entry(arch, target):
    name = f'bigquery-emulator-{version}-{arch}-{target}-full.tar.gz'
    return f'url "{base}/{name}"\n      sha256 "{checksums[name]}"'

formula = f'''class BigqueryEmulator < Formula
  desc "BigQuery emulator"
  homepage "https://github.com/guywaldman/bigquery-emulator"
  version "{version}"

  on_macos do
    on_arm do
      {entry('aarch64', 'apple-darwin')}
    end
    on_intel do
      {entry('x86_64', 'apple-darwin')}
    end
  end
  on_linux do
    on_arm do
      {entry('aarch64', 'unknown-linux-gnu')}
    end
    on_intel do
      {entry('x86_64', 'unknown-linux-gnu')}
    end
  end

  def install
    bin.install "bigquery-emulator"
  end

  test do
    assert_match version.to_s, shell_output("#{{bin}}/bigquery-emulator --version")
  end
end
'''
(directory / 'bigquery-emulator.rb').write_text(formula)
print(version)

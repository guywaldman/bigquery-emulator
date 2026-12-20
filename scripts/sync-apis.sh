#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
mkdir -p "$root/vendor/discovery"
tmp=$(mktemp -d "$root/vendor/.sync-XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
git clone --filter=blob:none --sparse https://github.com/googleapis/googleapis.git "$tmp/googleapis"
if [ "$#" -gt 0 ]; then git -C "$tmp/googleapis" checkout "$1"; fi
git -C "$tmp/googleapis" sparse-checkout set google/cloud/bigquery/storage/v1 google/cloud/bigquery/storage/v1beta2 google/api google/rpc
mkdir "$tmp/protos"
git -C "$tmp/googleapis" rev-parse HEAD > "$tmp/protos/REVISION"
curl -fsSL 'https://bigquery.googleapis.com/$discovery/rest?version=v2' -o "$tmp/bigquery-v2.json"
uv run --project "$root" --locked --no-dev python - "$tmp/bigquery-v2.json" <<'PYJSON'
import json, pathlib, sys
path = pathlib.Path(sys.argv[1])
path.write_text(json.dumps(json.loads(path.read_text()), sort_keys=True, indent=2) + "\n")
PYJSON
uv run --project "$root" --locked --no-dev python - "$tmp/googleapis" "$tmp/protos" <<'PY'
import pathlib, re, shutil, sys
source, dest = map(pathlib.Path, sys.argv[1:])
todo = [path for version in ('v1', 'v1beta2') for path in (source / 'google/cloud/bigquery/storage' / version).glob('*.proto')]
if not todo:
    raise SystemExit("No Storage v1 protos found")
seen = set()
while todo:
    path = todo.pop()
    relative = path.relative_to(source)
    if relative in seen:
        continue
    seen.add(relative)
    target = dest / relative
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(path, target)
    for imported in re.findall(r'import (?:public )?"([^"]+)"', path.read_text()):
        if not imported.startswith('google/protobuf/'):
            todo.append(source / imported)
shutil.copyfile(source / 'LICENSE', dest / 'LICENSE')
PY
mv "$tmp/bigquery-v2.json" "$root/vendor/discovery/bigquery-v2.json"
if [ -d "$root/vendor/googleapis" ]; then mv "$root/vendor/googleapis" "$tmp/previous"; fi
mv "$tmp/protos" "$root/vendor/googleapis"

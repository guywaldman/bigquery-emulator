#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 || ( $1 != assemble && $1 != publish ) ]]; then
  echo "Usage: $0 assemble VERSION ARTIFACT_DIR | publish VERSION TARGET_IMAGE" >&2
  exit 2
fi
mode=$1
version=$2
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo 'Expected a version such as 1.2.3 or 1.2.3-rc.1.' >&2
  exit 2
fi

if [[ $mode == assemble ]]; then
  dir=$3
  for flavor in full slim; do
    for arch in amd64 arm64; do
      case $arch in
        amd64) triple=x86_64-unknown-linux-gnu ;;
        arm64) triple=aarch64-unknown-linux-gnu ;;
      esac
      archive="$dir/bigquery-emulator-$version-$triple-$flavor-docker.tar"
      image="localhost/bq-release:$flavor-$arch"
      [[ -f $archive ]] || { echo "Missing archive: $archive" >&2; exit 1; }
      podman load --input "$archive"
      platform=$(podman image inspect --format '{{.Os}}/{{.Architecture}}' "$image")
      [[ $platform == "linux/$arch" ]] || { echo "Unexpected platform for $image: $platform" >&2; exit 1; }
    done
  done
  for flavor in full slim; do
    manifest="localhost/bq-release-manifest:$flavor"
    podman manifest create "$manifest" >/dev/null
    for arch in amd64 arm64; do
      podman manifest add "$manifest" "containers-storage:localhost/bq-release:$flavor-$arch" >/dev/null
    done
    podman manifest inspect "$manifest" | jq -e \
      '[.manifests[] | {os: .platform.os, arch: .platform.architecture}] | sort_by(.arch) == [{os: "linux", arch: "amd64"}, {os: "linux", arch: "arm64"}]' >/dev/null
  done
else
  target=$3
  if [[ -z $target || $target == *@* || ${target##*/} == *:* ]]; then
    echo 'Expected an untagged target image.' >&2
    exit 2
  fi
  for flavor in full slim; do
    if [[ $flavor == full ]]; then tag=$version; else tag="$version-slim"; fi
    tags=("$tag")
    if [[ $version != *-* ]]; then
      if [[ $flavor == full ]]; then tags+=(latest); else tags+=(slim); fi
    fi
    for tag in "${tags[@]}"; do
      podman manifest push --all "localhost/bq-release-manifest:$flavor" "docker://$target:$tag"
    done
  done
fi

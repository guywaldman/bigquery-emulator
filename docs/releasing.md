# Releasing

Releases are opt-in. Set the repository variable `RELEASE_ENABLED` to `true` and allow Actions to create pull requests. Release Please uses Conventional Commits to maintain a release PR on `main`. Review and merge it to start a release. A `RELEASE_PLEASE_TOKEN` secret for a GitHub App or PAT is optional, but needed if the release PR must trigger normal Actions checks. Events created with `GITHUB_TOKEN` do not trigger those workflows. Grant the token only the required repository permissions.

The workflow creates a draft release and tag, builds and smoke-tests full and slim binaries for Linux x86-64/ARM64, macOS x86-64/ARM64 and Windows x86-64, checks assets and assembles Linux multi-architecture images. Only a release created by Release Please on a push to `main` can publish. It attaches archives, a version-pinned `install.sh` and `SHA256SUMS`, pushes images to `ghcr.io/OWNER/REPOSITORY`, then publishes the draft. A failure before publication leaves the draft for inspection. A later tap update failure leaves the release published. Rerun failed jobs in the same workflow run after resolving the cause. Do not manually publish an incomplete draft.

Images use `VERSION` and `VERSION-slim` tags. Stable releases also update `latest` and `slim`. GHCR packages are private by default. If public pulls are desired, an owner must change package visibility after its first publication. An existing package must grant this repository's workflow permission to publish. No registry secret is needed for a linked package.

To use another registry, set `RELEASE_IMAGE` to an untagged image name and set `REGISTRY_USERNAME` and `REGISTRY_PASSWORD` secrets with push access. For example, `docker.io/USER/IMAGE` uses Docker Hub.

A manual `Release` workflow run builds and checks artifacts without publishing, on the selected branch. It requires the same hosted runner availability as a release. GitHub Actions artifacts are retained for seven days. The binary and image builds are unsigned. Checksums detect accidental corruption but do not verify publisher authenticity.

To inspect image manifests from downloaded workflow artifacts, install Podman and `jq` and use clean Podman storage.

```sh
scripts/publish-images.sh assemble 1.2.3 /path/to/artifacts
podman manifest inspect localhost/bq-release-manifest:full
podman manifest inspect localhost/bq-release-manifest:slim
```

To enable Homebrew updates for stable public releases, configure `HOMEBREW_TAP_TOKEN` with contents write access only to `guywaldman/homebrew-tap`. The update runs after publication. Forks, private repositories and manual runs cannot update the tap. Without the token, the update is skipped. The generated formula is available in the `release-generated` workflow artifact.

Verify downloaded release files against `SHA256SUMS` from the same release.

```sh
sha256sum --ignore-missing --check SHA256SUMS
```

#!/bin/sh
# Runs a command on Linux in a container, from any machine with Docker: the
# repo is mounted, and the toolchain, crates and
# build are kept in volumes between runs, one set per architecture.
# PLATFORM=linux/amd64 builds for x86_64 (emulated on an Apple silicon Mac).
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
name=$(basename "$repo")
platform=${PLATFORM:-}
arch=${platform#linux/}
suffix=${arch:+-$arch}
image=kagi-linux$suffix
container=kagi-linux$suffix-run

if [ -n "$(docker ps -aq --filter "name=^$container\$")" ]; then
    echo "A Linux build is already running in $container; follow it with: docker logs -f $container" >&2
    exit 1
fi

# Fewer jobs than Docker's CPUs: linking the debug binaries side by side
# runs out of memory in a VM with 8 GB.
docker build -q ${platform:+--platform "$platform"} -t "$image" "$repo/scripts/linux" >/dev/null
exec docker run --rm --name "$container" \
    ${platform:+--platform "$platform"} \
    -v "$repo:/src/$name" \
    -v "kagi-linux$suffix-rustup:/usr/local/rustup" \
    -v "kagi-linux$suffix-cargo:/usr/local/cargo/registry" \
    -v "kagi-linux$suffix-git:/usr/local/cargo/git" \
    -v "kagi-linux$suffix-target:/target" \
    -e CARGO_TARGET_DIR=/target \
    -e CARGO_BUILD_JOBS="${JOBS:-4}" \
    -w "/src/$name" \
    "$image" "$@"

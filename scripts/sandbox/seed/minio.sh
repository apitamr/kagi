#!/bin/sh
# The sandbox's sample bucket for MinIO: `sandbox`, its objects copied from
# seed/minio (folders, a picture, text, JSON and CSV, and media/'s files of
# every kind the preview draws or hands on, from ../media.sh), and a log past
# the 8 MiB the value panel reads, made here rather than kept in the repo.
set -e
tries=0
until mc alias set local http://minio:9000 kagi Kagi_sandbox_2026 >/dev/null 2>&1; do
    tries=$((tries + 1))
    if [ "$tries" -ge 60 ]; then
        echo "MinIO didn't answer within a minute" >&2
        exit 1
    fi
    sleep 1
done
mc mb --ignore-existing local/sandbox
mc cp --recursive /seed/minio/ local/sandbox/
yes "2026-10-24 08:00:00 INFO kagi sandbox: a line of a log too big to preview" \
    | head -c 9437184 > /tmp/server.log
mc cp /tmp/server.log local/sandbox/media/server.log

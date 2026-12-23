#!/bin/sh
# The sandbox EMQX's SCRAM user: kagi, its password Kagi_sandbox_2026.
api=http://emqx:18083/api/v5
until curl -sf -u kagi-key:Kagi_sandbox_2026_secret "$api/authentication" >/dev/null; do sleep 2; done
curl -s -u kagi-key:Kagi_sandbox_2026_secret -X POST -H 'Content-Type: application/json' \
  -d '{"user_id":"kagi","password":"Kagi_sandbox_2026"}' \
  "$api/authentication/scram:built_in_database/users" >/dev/null

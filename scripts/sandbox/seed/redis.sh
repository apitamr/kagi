#!/bin/sh
# The sandbox's sample keys for Redis, one of each type.
set -e
r() { redis-cli -h redis "$@" >/dev/null; }
until redis-cli -h redis ping >/dev/null 2>&1; do sleep 1; done
r SET greeting "halo, Kagi"
r SET counter 42
r SET session:token "abc123" EX 86400
r HSET customer:1 name "Ayu Lestari" city Jakarta email ayu@example.com
r HSET customer:2 name "Budi Santoso" city Bandung
r RPUSH queue:emails welcome@ayu receipt@budi reminder@dewi
r SADD tags vip new returning
r ZADD leaderboard 120 ayu 95 budi 300 taro
r XADD events '*' type signup user ayu
r XADD events '*' type order user budi total 125000
r -n 1 SET cache:home "<html>…</html>"

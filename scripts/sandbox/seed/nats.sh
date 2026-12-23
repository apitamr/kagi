#!/bin/sh
# The sandbox's NATS server: a stream of orders, a key-value bucket of
# settings, an object store with a file, then orders and telemetry every
# second (the orders kept by the stream too).
export NATS_URL=nats://nats:4222
until nats server check connection >/dev/null 2>&1; do sleep 1; done
nats stream add ORDERS --subjects 'orders.>' --storage file --retention limits \
  --max-msgs=-1 --max-bytes=-1 --max-age=30d --replicas 1 --discard old \
  --dupe-window 2m --defaults >/dev/null 2>&1 || true
nats kv add config --history 5 >/dev/null 2>&1 || true
nats kv put config app.theme dark >/dev/null 2>&1
nats kv put config app.lang en >/dev/null 2>&1
nats kv put config feature.search on >/dev/null 2>&1
nats kv put config limits.rate 100/m >/dev/null 2>&1
nats kv put config ops.maintenance '{"from":"02:00","to":"03:00"}' >/dev/null 2>&1
nats object add assets >/dev/null 2>&1 || true
printf 'Kagi sandbox report\n' > /tmp/report.txt
nats object put assets /tmp/report.txt --name reports/sandbox.txt >/dev/null 2>&1 || true
n=0
while true; do
  n=$((n + 1))
  for region in eu us ap; do
    nats pub "orders.$region.created" "{\"id\":\"ord_$n$region\",\"total\":$((n % 300 + 12)).5}" >/dev/null 2>&1
  done
  nats pub "telemetry.edge-1.cpu" "{\"pct\":$((30 + n % 50))}" >/dev/null 2>&1
  if [ $((n % 10)) -eq 0 ]; then
    nats kv put config limits.rate "$((90 + n % 20))/m" >/dev/null 2>&1
  fi
  sleep 1
done

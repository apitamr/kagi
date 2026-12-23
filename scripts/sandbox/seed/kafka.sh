#!/bin/sh
# The sandbox's Redpanda: orders in three partitions, payments in one, a
# consumer group (billing) that read the first orders and stopped, so it
# lags, then an order every three seconds.
export RPK_BROKERS=redpanda:9092
rpk topic create orders -p 3 -r 1 >/dev/null 2>&1 || true
rpk topic create payments -p 1 -r 1 >/dev/null 2>&1 || true
n=0
for region in eu us ap eu us ap eu us ap; do
  n=$((n + 1))
  printf '{"id":"ord_%s","region":"%s","total":%s.5}\n' "$n" "$region" "$((n * 17 % 300 + 12))" \
    | rpk topic produce orders -k "ord_$n" -H "source:sandbox" >/dev/null 2>&1
done
printf '{"order":"ord_1","amount":29.5}\n' | rpk topic produce payments -k ord_1 >/dev/null 2>&1
# Billing reads a few and stops: its lag is what came after.
rpk topic consume orders -g billing -n 4 >/dev/null 2>&1 || echo "kafka-seed: billing group failed" >&2
while true; do
  n=$((n + 1))
  printf '{"id":"ord_%s","total":%s.5}\n' "$n" "$((n * 17 % 300 + 12))" \
    | rpk topic produce orders -k "ord_$n" >/dev/null 2>&1
  sleep 3
done

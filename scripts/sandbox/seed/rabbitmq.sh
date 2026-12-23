#!/bin/sh
# The sandbox's RabbitMQ: a topic exchange of orders bound to two queues
# (one quorum, with a dead-letter queue), a direct one of emails, a
# second virtual host, a few messages of each kind, then an order every
# five seconds.
api=http://rabbitmq:15672/api
auth=kagi:Kagi_sandbox_2026
# Each step says when it fails, and the seed goes on with the next.
call() {
  curl -fsS -u "$auth" -H 'content-type: application/json' -X "$1" "$api$2" ${3:+-d "$3"} >/dev/null \
    || echo "rabbitmq-seed: $1 $2 failed" >&2
}

call PUT /exchanges/%2F/orders '{"type":"topic","durable":true}'
call PUT /exchanges/%2F/emails '{"type":"direct","durable":true}'
call PUT /exchanges/%2F/orders.dlx '{"type":"fanout","durable":true}'
call PUT /queues/%2F/orders.dlq '{"durable":true}'
call PUT /queues/%2F/orders.created '{"durable":true,"arguments":{"x-queue-type":"quorum","x-dead-letter-exchange":"orders.dlx","x-max-length":500}}'
call PUT /queues/%2F/orders.paid '{"durable":true,"arguments":{"x-max-length":500}}'
call PUT /queues/%2F/emails.outbox '{"durable":true}'
call POST /bindings/%2F/e/orders/q/orders.created '{"routing_key":"order.created.*"}'
call POST /bindings/%2F/e/orders/q/orders.paid '{"routing_key":"order.paid.*"}'
call POST /bindings/%2F/e/emails/q/emails.outbox '{"routing_key":"send"}'
call POST /bindings/%2F/e/orders.dlx/q/orders.dlq '{"routing_key":""}'
call PUT /vhosts/staging '{}'
call PUT /permissions/staging/kagi '{"configure":".*","write":".*","read":".*"}'
call PUT /queues/staging/jobs '{"durable":true}'

publish() {
  call POST "/exchanges/%2F/$1/publish" \
    "{\"properties\":{\"content_type\":\"$4\",\"delivery_mode\":2,\"headers\":{\"source\":\"sandbox\"}},\"routing_key\":\"$2\",\"payload\":$3,\"payload_encoding\":\"string\"}"
}

# Only once: a queue kept from an earlier run already has them.
ready=$(curl -fsS -u "$auth" "$api/queues/%2F/emails.outbox" | sed -n 's/.*"messages_ready":\([0-9]*\).*/\1/p')
if [ "${ready:-0}" -eq 0 ]; then
  publish emails send '"{\"to\":\"ana@example.com\",\"template\":\"welcome\"}"' application/json
  publish emails send '"{\"to\":\"budi@example.com\",\"template\":\"receipt\"}"' application/json
  publish amq.default orders.dlq '"{\"id\":\"ord_bad1\",\"error\":\"card declined\"}"' application/json
  publish amq.default orders.dlq '"plain text left over"' text/plain
fi

n=0
while true; do
  n=$((n + 1))
  for region in eu us ap; do
    publish orders "order.created.$region" "\"{\\\"id\\\":\\\"ord_$n$region\\\",\\\"total\\\":$((n % 300 + 12)).5}\"" application/json
  done
  if [ $((n % 3)) -eq 0 ]; then
    publish orders order.paid.eu "\"{\\\"id\\\":\\\"ord_${n}eu\\\"}\"" application/json
  fi
  sleep 5
done

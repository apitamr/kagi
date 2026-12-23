#!/bin/sh
# The sandbox's broker traffic: a made-up plant's lines, each machine's
# state retained, its readings every second, an alarm now and then.
p() { mosquitto_pub -h mqtt "$@"; }
until p -t kagi/ready -m 1 2>/dev/null; do sleep 1; done
p -r -q 1 -t factory/line-1/press-01/status -m '{"state":"running","shift":"B"}'
p -r -q 1 -t factory/line-1/press-02/status -m '{"state":"idle","shift":"B"}'
p -r -q 1 -t factory/line-2/oven-01/door -m closed
n=0
while true; do
  n=$((n + 1))
  p -t factory/line-1/press-01/temp -m "{\"t\":$((68 + n % 5)).$((n % 10)),\"unit\":\"C\"}"
  p -t factory/line-1/press-02/temp -m "{\"t\":$((72 + n % 4)).$((n * 7 % 10)),\"unit\":\"C\"}"
  p -q 1 -t factory/line-2/oven-01/temp -m "{\"t\":$((180 + n % 3)).$((n * 3 % 10)),\"unit\":\"C\"}"
  p -t factory/energy/meter-a/kw -m "$((400 + n % 25)).$((n % 10))"
  # A vibration sensor publishing CBOR: {"rms": 1, "hz": 120}.
  if [ $((n % 5)) -eq 0 ]; then
    printf '\242\143rms\001\142hz\030\170' | p -t factory/line-1/press-01/vibration -s
  fi
  if [ $((n % 15)) -eq 0 ]; then
    p -q 2 -t factory/line-1/press-02/alarm -m '{"code":"E214","level":"warn","msg":"oil low"}'
  fi
  sleep 1
done

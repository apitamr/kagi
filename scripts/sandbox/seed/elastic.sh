#!/bin/sh
# The sample shop in Elasticsearch and OpenSearch: orders with a nested
# list of lines, customers, an alias over the two and a data stream.
set -e

seed() {
    base="$1"
    until curl -sf "$base/_cluster/health" >/dev/null; do sleep 1; done
    # Its last step: a seed stopped before it starts again.
    curl -sf "$base/events/_count" >/dev/null 2>&1 && return 0
    curl -s -X DELETE "$base/orders,customers" >/dev/null || true
    json() { curl -sf -H 'Content-Type: application/json' "$@" >/dev/null; }
    json -X PUT "$base/customers" -d '{"mappings":{"properties":{
        "name":{"type":"text","fields":{"keyword":{"type":"keyword"}}},
        "email":{"type":"keyword"},
        "joined":{"type":"date"},
        "address":{"properties":{"city":{"type":"keyword"},"country":{"type":"keyword"}}}
    }}}'
    json -X PUT "$base/orders" -d '{"mappings":{"properties":{
        "customer":{"type":"keyword"},
        "status":{"type":"keyword"},
        "total":{"type":"scaled_float","scaling_factor":100},
        "items":{"type":"integer"},
        "paid":{"type":"boolean"},
        "placed":{"type":"date"},
        "note":{"type":"text"},
        "lines":{"type":"nested","properties":{"sku":{"type":"keyword"},"qty":{"type":"integer"}}}
    }}}'
    curl -sf -H 'Content-Type: application/x-ndjson' -X POST "$base/_bulk?refresh=true" --data-binary '{"index":{"_index":"customers","_id":"1"}}
{"name":"Dewi Lestari","email":"dewi@example.com","joined":"2024-02-11","address":{"city":"Bandung","country":"ID"}}
{"index":{"_index":"customers","_id":"2"}}
{"name":"Budi Santoso","email":"budi@example.com","joined":"2024-06-03","address":{"city":"Jakarta","country":"ID"}}
{"index":{"_index":"customers","_id":"3"}}
{"name":"Maya Putri","email":"maya@example.com","joined":"2025-01-20","address":{"city":"Surabaya","country":"ID"}}
{"index":{"_index":"orders","_id":"1001"}}
{"customer":"1","status":"paid","total":120.5,"items":2,"paid":true,"placed":"2026-10-01T09:30:00Z","note":"gift wrap, please","lines":[{"sku":"TEA-01","qty":1},{"sku":"MUG-02","qty":1}]}
{"index":{"_index":"orders","_id":"1002"}}
{"customer":"2","status":"open","total":45,"items":1,"paid":false,"placed":"2026-10-03T14:05:00Z","lines":[{"sku":"TEA-01","qty":1}]}
{"index":{"_index":"orders","_id":"1003"}}
{"customer":"1","status":"shipped","total":310.25,"items":4,"paid":true,"placed":"2026-10-07T18:45:00Z","note":"leave at the door","lines":[{"sku":"PRESS-03","qty":2},{"sku":"MUG-02","qty":2}]}
{"index":{"_index":"orders","_id":"1004"}}
{"customer":"3","status":"open","total":18.75,"items":1,"paid":false,"placed":"2026-10-09T08:15:00Z","lines":[{"sku":"FILTER-04","qty":1}]}
' >/dev/null
    json -X POST "$base/_aliases" -d '{"actions":[
        {"add":{"index":"orders","alias":"shop"}},
        {"add":{"index":"customers","alias":"shop"}}
    ]}'
    json -X PUT "$base/_index_template/events" -d '{
        "index_patterns":["events*"],"data_stream":{},
        "template":{"mappings":{"properties":{"level":{"type":"keyword"},"message":{"type":"text"}}}}
    }'
    json -X POST "$base/events/_doc?refresh=true" \
        -d '{"@timestamp":"2026-10-09T08:15:00Z","level":"info","message":"order 1004 placed"}'
}

seed http://elastic:sandbox@elasticsearch:9200
seed http://opensearch:9200

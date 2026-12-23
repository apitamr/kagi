#!/usr/bin/env bash
# The servers the drivers' integration tests run against, as their module
# docs start them: `start` starts them, `wait` waits until each answers and
# seeds what needs it, so the tests can build in between. Run from the
# repository root; the ports match the KAGI_TEST_* variables in
# .github/workflows/drivers.yml.
set -euo pipefail

run() { docker run -d --name "$@" >/dev/null; }

# Waits up to $1 tries, two seconds apart, for the rest of the line to succeed.
wait_for() {
    local tries=$1
    shift
    for _ in $(seq "$tries"); do
        "$@" >/dev/null 2>&1 && return
        sleep 2
    done
    echo "gave up waiting for: $*" >&2
    return 1
}

start() {
    # Socket folders the servers' own users can write.
    mkdir -m 777 /tmp/pgsock /tmp/mysqld /tmp/mariadbd

    run pg -p 54329:5432 -v /tmp/pgsock:/var/run/postgresql -e POSTGRES_HOST_AUTH_METHOD=trust postgres:17
    run postgis -p 55433:5432 -e POSTGRES_HOST_AUTH_METHOD=trust postgis/postgis:17-3.5
    run kagi-mysql -p 33061:3306 -v /tmp/mysqld:/var/run/mysqld -e MYSQL_ROOT_PASSWORD=pw -e MYSQL_DATABASE=shop mysql:8
    run kagi-mariadb -p 33062:3306 -v /tmp/mariadbd:/run/mysqld -e MARIADB_ROOT_PASSWORD=pw -e MARIADB_DATABASE=shop mariadb:11
    run m1 -p 27019:27017 mongo:7.0
    run m2 -p 27020:27017 -e MONGO_INITDB_ROOT_USERNAME=root -e MONGO_INITDB_ROOT_PASSWORD=secret mongo:7.0
    run m3 -p 27021:27017 mongo:7.0 --replSet rs0
    run redis -p 63790:6379 redis:7
    run valkey -p 63791:6379 valkey/valkey:8
    run mssql -p 14330:1433 -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD=Kagi_db_2026 mcr.microsoft.com/mssql/server:2022-latest
    run clickhouse -p 18123:8123 -e CLICKHOUSE_USER=app -e CLICKHOUSE_PASSWORD=secret clickhouse/clickhouse-server:25.8
    run kagi-crdb -p 26257:26257 cockroachdb/cockroach:v25.2.4 start-single-node --insecure
    run kagi-crate -p 55440:5432 crate:5.10 -Cdiscovery.type=single-node
    run kagi-trino -p 58088:8080 trinodb/trino:476
    run kagi-vitess -p 33577:33577 vitess/vttestserver:mysql80 /vt/bin/vttestserver \
        --port=33574 --keyspaces=shop --num_shards=1 --mysql_bind_host=0.0.0.0
}

ready() {
    wait_for 60 docker exec pg pg_isready -q
    wait_for 60 docker exec postgis pg_isready -q
    wait_for 60 docker exec kagi-mysql mysql -uroot -ppw -e 'select 1' shop
    wait_for 60 docker exec kagi-mariadb mariadb -uroot -ppw -e 'select 1' shop

    # The client certificates MySQL made for itself, for the TLS tests.
    docker cp kagi-mysql:/var/lib/mysql/. /tmp/mysql-all
    mkdir -p /tmp/mysql-certs && cp /tmp/mysql-all/*.pem /tmp/mysql-certs/

    # CockroachDB's tests run on a database of their own; Vitess takes its time
    # to start its tablets.
    wait_for 60 docker exec kagi-crdb cockroach sql --insecure -e 'CREATE DATABASE IF NOT EXISTS kagi_test'
    wait_for 90 docker exec kagi-vitess mysql -h127.0.0.1 -P33577 -e 'select 1'
    wait_for 60 docker exec kagi-crate crash -c 'SELECT 1'

    # Trino's memory catalog holds the sandbox's shop once it answers.
    wait_for 90 sh -c "curl -fsS http://127.0.0.1:58088/v1/info | grep -q '\"starting\":false'"
    docker exec -i kagi-trino trino < scripts/sandbox/seed/trino.sql
}

case ${1:-} in
    start) start ;;
    wait) ready ;;
    *) echo "usage: $0 start|wait" >&2; exit 2 ;;
esac

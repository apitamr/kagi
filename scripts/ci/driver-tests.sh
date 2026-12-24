#!/usr/bin/env bash
# Runs the drivers' integration tests against the servers
# scripts/ci/driver-servers.sh started, each engine in its own log group.
# Runs them all, then fails if any failed.
set -uo pipefail

failed=()

# Runs `cargo test -p kagi-drivers` with the rest of the line, under the title $1.
drivers() {
    local title=$1
    shift
    echo "::group::$title"
    cargo test -p kagi-drivers "$@" || failed+=("$title")
    echo "::endgroup::"
}

# The TLS test needs a PostgreSQL server with its own certificate; the
# socket tests run on their own, below.
drivers PostgreSQL postgres -- --ignored \
    --skip tls_modes_encrypt_and_check_the_certificate --skip a_socket_connects
# SingleStore's image wants a licence key and Apache Doris needs a frontend
# and a backend too heavy for the runner: their tests run by hand only.
drivers MySQL mysql -- --ignored \
    --skip a_socket_in_the_url --skip singlestore_tests --skip doris_tests
# mongodump and mongorestore run from the server's own image.
PATH="$PWD/scripts/sandbox/mongo-tools:$PATH" \
    drivers MongoDB mongo -- --ignored --test-threads=1
drivers Redis redis -- --ignored
drivers ClickHouse clickhouse -- --ignored
drivers Trino trino -- --ignored
drivers "SQL Server" sqlserver -- --ignored --test-threads=1
KAGI_TEST_REDIS=redis://127.0.0.1:63791 drivers "Valkey (the Redis driver)" redis -- --ignored

# The same servers through their Unix sockets, mounted from the containers.
KAGI_TEST_POSTGRES="host=/tmp/pgsock user=postgres dbname=postgres" \
KAGI_TEST_MYSQL="mysql://root:pw@localhost/shop?socket=/tmp/mysqld/mysqld.sock" \
KAGI_TEST_MARIADB="mariadb://root:pw@localhost/shop?socket=/tmp/mariadbd/mysqld.sock" \
    drivers "Unix sockets" -- --ignored --exact \
    postgres::tests::a_socket_connects_by_its_folder_or_its_file \
    mysql::tests::a_socket_in_the_url_connects_through_it

if ((${#failed[@]})); then
    printf 'failed: %s\n' "${failed[@]}" >&2
    exit 1
fi

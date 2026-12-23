# The Linux build `make linux-check` and `make linux-build` run in (scripts/linux.sh).
FROM rust:1-bookworm
COPY deps.sh /tmp/deps.sh
RUN /tmp/deps.sh && rm -rf /var/lib/apt/lists/* /tmp/deps.sh

ARG BASE_REGISTRY=docker.io/library
FROM ${BASE_REGISTRY}/rust:1.98.1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p cnox-server -p cnox-cli

FROM ${BASE_REGISTRY}/debian:bookworm-slim
RUN groupadd --system --gid 10001 cnox && useradd --system --uid 10001 --gid 10001 --home-dir /data cnox \
    && install -d -o cnox -g cnox -m 0700 /data
COPY --from=build /src/target/release/cnox-server /src/target/release/cnoxctl /usr/local/bin/
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/cnox-server"]
CMD ["serve", "--config", "/etc/cnox/cnox.toml"]

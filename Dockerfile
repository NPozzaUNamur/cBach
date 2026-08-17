# syntax=docker/dockerfile:1

# --- build stage ---
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p cbach-service -p cbach-cli -p cbach-bridge -p cbach-aggregator

# --- runtime stage ---
FROM debian:bookworm-slim
COPY --from=build /src/target/release/cbach-service /usr/local/bin/cbach-service
COPY --from=build /src/target/release/cbach-cli /usr/local/bin/cbach-cli
COPY --from=build /src/target/release/cbach-bridge /usr/local/bin/cbach-bridge
COPY --from=build /src/target/release/cbach-aggregator /usr/local/bin/cbach-aggregator
# This image carries the platform only. An application that adds device binaries
# — the hospital demo's `cbach-bed` and `cbach-phone`, for instance — layers them
# on top of it with its own `FROM cbach:<tag>`.
# Bind all interfaces so the container is reachable from the host / other nodes.
ENV CBACH_BIND=0.0.0.0:2138
EXPOSE 2138
# Default to the service; the CLI is run on demand (e.g. via docker compose).
CMD ["cbach-service"]

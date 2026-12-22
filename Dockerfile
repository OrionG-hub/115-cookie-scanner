FROM rust:1-alpine AS builder

RUN apk add --no-cache musl-dev

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo "fn main() {}" > src/main.rs
RUN cargo build --release --locked && rm -rf src

COPY src ./src
COPY static ./static
COPY templates ./templates
RUN touch src/main.rs && cargo build --release --locked

FROM alpine:3

ENV PORT=8080 \
    UPSTREAM_TIMEOUT=12 \
    STATUS_TIMEOUT=35

COPY --from=builder /app/target/release/cookie-scanner-115 /usr/local/bin/cookie-scanner-115

USER nobody
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/cookie-scanner-115"]

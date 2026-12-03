# The image of via: one static program, and nothing else.

FROM rust:1.85.1-alpine3.21@sha256:4333721398de61f53ccbe53b0b855bcc4bb49e55828e8f652d7a8ac33dd0c118 AS build

# A C compiler for the two dependencies written in C, both compiled into the
# program: SQLite, and the primitives of TLS.
RUN apk add --no-cache build-base

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
COPY templates templates
COPY assets assets
RUN cargo build --release --locked

# The directory of the database, owned by the user the service runs as: a
# volume mounted there starts with that owner.
RUN mkdir /data

FROM scratch

COPY --from=build /src/target/release/via /via
COPY --from=build --chown=65534:65534 /data /data

USER 65534:65534
ENV VIA_LISTEN=0.0.0.0:8080 \
    VIA_DATA_DIR=/data
EXPOSE 8080
ENTRYPOINT ["/via"]

# Curio's server in a container. Build it from the top folder of the source:
#   docker build -f server/Dockerfile -t curio-server .
# compose.yaml beside this file runs the image of a release, or this one with `image: curio-server`.

FROM node:22-trixie-slim AS web
WORKDIR /curio/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
WORKDIR /curio
COPY . .
RUN cd web && CURIO_PSEUDO=0 npm run build

FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends g++ make
WORKDIR /curio
COPY . .
COPY --from=web /curio/target/web-dist target/web-dist
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/built \
    CARGO_TARGET_DIR=/built CARGO_PROFILE_RELEASE_INCREMENTAL=false CURIO_SKIP_WEB=1 cargo build --release --locked --no-default-features --features server --bin curio-server \
    && cp /built/release/curio-server /curio-server

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg fonts-dejavu-core tini tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 1000 --create-home curio \
    && install -d -o curio -g curio /data /libraries
COPY --from=build /curio-server /usr/local/bin/curio-server
COPY LICENSE LICENSING.md /usr/share/doc/curio-server/
USER curio
# the container's own network is the only way in, and what of it others reach is decided where the container is run
ENV CURIO_DATA=/data CURIO_NETWORK=1
# kept when the container is replaced, also by someone who mounted nothing
VOLUME ["/data", "/libraries"]
EXPOSE 41735
HEALTHCHECK --start-period=30s CMD ["curio-server", "status"]
# tini collects what programs that Curio started leave behind
ENTRYPOINT ["tini", "--", "curio-server"]
CMD ["serve"]

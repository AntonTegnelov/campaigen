FROM rust:1.100.1-slim-trixie AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock clippy.toml ./
COPY .cargo .cargo
COPY .sqlx .sqlx
COPY crates crates
# Queries are checked against the committed .sqlx cache; no database here.
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked --bin campaigen-server

FROM node:22.23.4-trixie-slim AS web
WORKDIR /src/web
RUN npm install --global pnpm@12.27.0
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web .
RUN pnpm build

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=server /src/target/release/campaigen-server /usr/local/bin/campaigen-server
COPY --from=web /src/web/build /app/web
ENV WEB_DIR=/app/web
EXPOSE 8080
ENTRYPOINT ["campaigen-server"]
CMD ["serve"]

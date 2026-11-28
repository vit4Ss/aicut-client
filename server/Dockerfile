# Build: docker build -t aicut-server server/

# Admin app (Vue): built into internal/admin/dist/app, embedded in the server binary.
FROM node:22-slim AS web
WORKDIR /web
COPY admin-web/package.json admin-web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY admin-web/ ./
RUN npm run build

FROM golang:1.26-alpine AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
COPY --from=web /internal/admin/dist/app ./internal/admin/dist/app
ARG VERSION=dev
RUN CGO_ENABLED=0 go build -trimpath -ldflags "-s -w -X main.version=${VERSION}" -o /aicut-server ./cmd/aicut-server
# /data (client installers): a new volume mounted there takes this owner, so the nonroot server can write it
RUN mkdir -p /out/data/releases

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /aicut-server /aicut-server
COPY --from=build --chown=65532:65532 /out/data /data
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/aicut-server"]
CMD ["serve"]

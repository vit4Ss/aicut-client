# Build: docker build -t aicut-server server/
FROM golang:1.26-alpine AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
ARG VERSION=dev
RUN CGO_ENABLED=0 go build -trimpath -ldflags "-s -w -X main.version=${VERSION}" -o /aicut-server ./cmd/aicut-server

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /aicut-server /aicut-server
EXPOSE 8080
USER nonroot
ENTRYPOINT ["/aicut-server"]
CMD ["serve"]

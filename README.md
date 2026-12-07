# GeoIP Service

A fast, lightweight web service written in Rust (using Axum) that returns geolocation data
(country, city, coordinates, timezone) for an IP address, using a local
[MaxMind DB](https://dev.maxmind.com/geoip/geolite2-free-geolocation-data).

Weather, forecast and datetime endpoints used to live here too; they moved to the separate
Pico weather station server.

## Features

* **IP Geolocation:** Country, city, coordinates and timezone for a given IP address or the caller's IP
  (honours `X-Forwarded-For` behind a reverse proxy).
* **Docker Ready:** Prebuilt image `ljufa/geoip`, built by CI on every push to `main`.

## Prerequisites

1.  **MaxMind GeoLite2 Database:** You need a MaxMind City database file (`city.mmdb`). You can download a free GeoLite2 City database from MaxMind.
2.  **Rust & Cargo (for local development):** If you wish to build from source.
3.  **Docker & Docker Compose (for containerized deployment):** Recommended for running the service.

## Setup & Configuration

1.  **Clone the repository:**
    ```bash
    git clone <repository-url>
    cd geoip
    ```

2.  **MaxMind Database:**
    Place your `city.mmdb` file in the root of the project or update the path in `docker-compose.yaml` to point to its location. By default, the `docker-compose.yaml` expects it at `/city.mmdb` inside the container, which you might want to mount as a volume.

## Running with Docker Compose

The easiest way to run the service is using Docker Compose.

You can use the prebuilt image published to Docker Hub, or build it locally.

### Using the Prebuilt Image
Create a `docker-compose.yaml` file:

```yaml
version: "3"
services:
  geoip:
    image: ljufa/geoip:latest
    container_name: geoip
    restart: unless-stopped
    ports:
      - "8080:8080"
    environment:
      - SERVER_BIND_ADDRESS=0.0.0.0:8080
      - DB_FILE_PATH=/city.mmdb
      - RUST_LOG=geoip=info,tower_http=info,hyper=info
    volumes:
      - ./city.mmdb:/city.mmdb:ro
```

Run it using:

```bash
docker-compose up -d
```

### Building Locally

If you have the source code, you can build and run it using the provided `docker-compose.yaml`:

```bash
docker-compose up -d --build
```

This will build the Docker image and start the `geoip` service, exposing it on port `8080`.

## API Endpoints

*   **`GET /ip`** or **`GET /ip/:ip`**
    Returns geolocation data for the caller's IP or the specified IP address.

## Development

To run the project locally without Docker:

```bash
export DB_FILE_PATH=./data/city.mmdb # Path to your MaxMind DB
export SERVER_BIND_ADDRESS=0.0.0.0:8080
cargo run
```

## License

MIT License

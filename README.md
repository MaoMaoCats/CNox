# CNox

CNox is a single-node, self-hosted notification service. Integrations use REST and an authenticated WebSocket. Each running client keeps one connection to its registered server. The server stores credentials, subscriptions, pending delivery, callbacks, and revocations in local files.

This is the initial alpha. See [implementation status](docs/status.md) for verified behavior and release gaps.

## Run locally

Requires Rust 1.98.1. From the repository root:

```sh
cargo build --locked -p cnox-server -p cnox-cli -p cnox-linux
target/debug/cnox-server key-create --owner payments
target/debug/cnox-server serve --config configs/cnox-local.toml
```

Save the returned `api_key` securely. Key creation and revocation use the offline storage lock. The sample HTTP configuration accepts loopback connections only. Production deployments use HTTPS/WSS at a reverse proxy. See [deployment](docs/deployment.md).

In another terminal:

```sh
export CNOX_SERVER=http://127.0.0.1:8080
read -rsp 'CNox API key: ' CNOX_API_KEY
export CNOX_API_KEY

target/debug/cnoxctl --insecure-local request POST /api/v1/pools \
  --json '{"name":"Gateway alerts","invite":{"max_uses":2}}'

target/debug/cnox-linux --insecure-local register "$CNOX_SERVER" 'Linux desktop'
target/debug/cnox-linux --insecure-local join
target/debug/cnox-linux --insecure-local listen
```

Enter the invitation ID when prompted and review the provider and permissions before accepting. On Windows use `cnox-windows.exe` in place of `cnox-linux`. Desktop clients support importing PNG and JPEG invitation images with `join --qr-image FILE`. Device registration and subscription commands require exclusive access to the client data directory, so stop the listener before changing settings.

## Send an alert

Replace the pool ID with the value returned when you created the pool.

```sh
curl --fail-with-body "$CNOX_SERVER/api/v1/notifications" \
  -H "Authorization: Bearer $CNOX_API_KEY" \
  -H 'Content-Type: application/json' \
  -H 'Idempotency-Key: gateway-incident-2833' \
  --data '{"pool_id":"REPLACE_WITH_POOL_ID","title":"Gateway timeout","targets":{"type":"all"},"ttl_seconds":3600}'
```

HTTP 202 acknowledges a durable queue transaction. Use the delivery endpoint to track device acknowledgements. See the [REST reference](docs/api.md), [OpenAPI contract](docs/openapi.yaml), [WebSocket protocol](docs/protocol.md), and [payment gateway example](examples/payment-gateway/demo.py).

## Install clients

- **Linux**. Use the x86-64 or ARM64 binary or the package from a matching CI run. The desktop session needs a Freedesktop notification daemon. Link buttons use `xdg-open`. Selectable text dialogs use `zenity`. An optional [systemd user unit](packaging/cnox-client.service) starts the receiver with a supported graphical session.
- **Windows**. Use the standalone executable or the per-user installer from a Windows CI run. Run `cnox-windows.exe register https://YOUR-SERVER "Windows desktop"`, then `join` and `listen`. The listener registers the per-user toast application identity when it starts.
- **Android**. Install the debug APK for testing or sign a release APK for distribution. Open CNox, allow notifications, register against an HTTPS origin, and start background delivery. See [Android builds and operation](docs/android.md).

## Development

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

[Architecture](docs/architecture.md) · [Threat model](docs/security.md) · [Performance](docs/performance.md) · [Contributing](CONTRIBUTING.md)

# Performance

## Reproduce the loopback measurement

```sh
cargo test --release --locked -p cnox-server --test lifecycle \
  loopback_delivery_benchmark -- --ignored --nocapture
```

The benchmark runs the release-mode server and a simulated device on the same machine. It measures from an HTTP notification request to receiving the WebSocket event, including the durable journal append. The simulated device acknowledges each event before the next iteration. There are 20 warm-up deliveries and 100 measured deliveries.

## Local result

Measured December 17, 2026 on Fedora 45 and an Intel Core i5-13400F. TCP_NODELAY was enabled on accepted server sockets. The test used one client and loopback HTTP/WS.

| Samples | p50 | p95 | p99 | Maximum |
|---:|---:|---:|---:|---:|
| 100 | 0.237 ms | 0.390 ms | 0.418 ms | 0.426 ms |

The measurement excludes TLS and operating-system notification presentation. Android battery usage, wakeups, idle network traffic and 10,000-device capacity are unmeasured.

## Linux idle receiver

On the same Fedora 45 host, the standalone Linux receiver stayed connected for a 45.01-second sample with a five-second server heartbeat. Process accounting recorded zero CPU ticks and RSS stayed at 10.75 MiB across ten samples. The test used a single loopback WS connection and excludes the graphical window, TLS and longer-duration background effects.

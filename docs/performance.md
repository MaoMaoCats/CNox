# Performance

## Reproduce the loopback measurement

```sh
cargo test --release --locked -p cnox-server --test lifecycle \
  loopback_delivery_benchmark -- --ignored --nocapture
```

The benchmark runs the release-mode server and a simulated device on the same machine. It measures from an HTTP notification request to receiving the WebSocket event, including the snapshot commit. The simulated device acknowledges each event before the next iteration. There are 20 warm-up deliveries and 100 measured deliveries.

## Local result

Measured December 17, 2026 on Fedora 45 and an Intel Core i5-13400F. TCP_NODELAY was enabled on accepted server sockets. The test used one client and loopback HTTP/WS.

| Samples | p50 | p95 | p99 | Maximum |
|---:|---:|---:|---:|---:|
| 100 | 0.241 ms | 0.377 ms | 0.423 ms | 0.508 ms |

The measurement excludes TLS and operating-system notification presentation. CPU, RAM, Android battery usage, wakeups, idle network traffic and 10,000-device capacity are unmeasured.

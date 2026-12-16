# Architecture

- `cnox-protocol` defines the JSON envelope, invitation origin rules and notification payloads.
- `cnox-server` implements Axum REST routes and separate service and device sessions. Pool-scoped operations resolve the authenticated tenant before touching the resource. A durable outbox holds device events ordered by sequence.
- `cnox-storage` is a single-writer store. It exclusively locks a directory and stages a versioned, SHA-256-checksummed snapshot in the same directory. Each commit flushes the staged file, atomically replaces the prior snapshot and synchronizes the directory on Unix. Failed updates before replacement preserve the previous state. Unsupported schemas and corrupt snapshots fail startup. The store is capped at 64 MiB per snapshot.
- `cnox-client-core` owns device identity, invitation handling, reconnect, local history and event application. Client state retains a sequence watermark so acknowledged events can be replayed without redisplaying them after acknowledgement loss. Native side effects and local storage are separate systems. An interruption between displaying and persisting may result in a duplicate popup.
- `cnox-linux`, `cnox-windows` and `cnox-android` bind to native desktop notifications, WinRT, and Android notification services respectively. Android hosts the shared Rust client through JNI.
- `cnox-sdk` provides HTTP methods and a WebSocket connector. `cnoxctl` provides a JSON interface to REST.

The server serializes writes and publishes changes to connected sessions once the transaction commits. Its 1,000-event normal queue bound reserves room up to 2,000 events for control messages, including revocations. The storage cap applies across tenants. One device with a full queue can cause a fan-out transaction to fail, leaving the transaction safe to retry. This implementation scans snapshot indexes and rewrites the snapshot on every write. The design trades throughput for straightforward single-node recovery.

DMS enrollment is a device-authorized relationship. Configuration versions increase monotonically and the device receives additions and removals. A service can manage its own tenant's pools. Managed assignments cannot absorb a manually joined membership or one owned by another service.

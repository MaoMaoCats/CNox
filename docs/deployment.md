# Deployment

## Docker Compose with Caddy

Point a DNS record at the host and allow inbound TCP ports 80 and 443 for Caddy. Set the same HTTPS origin in `configs/cnox-proxy.toml` as the hostname in `.env`.

```sh
printf '%s\n' 'CNOX_DOMAIN=cnox.example.com' > .env
docker compose build
docker compose run --rm cnox key-create --data-dir /data --owner payments
docker compose up -d
curl --fail https://cnox.example.com/ready
```

The CNox service has no published ports. Caddy and CNox share an internal network. The `CNOX_TRUST_PRIVATE_PROXY_NETWORK` flag permits the CNox container to bind its private network interface. Anyone able to join that network can bypass proxy-side controls, so isolate it from other containers. The named volume is owned by UID 10001. On SELinux hosts the configuration binds use private relabeling.

For a host binary behind an existing HTTPS proxy, bind CNox to loopback, configure `public_url` to the external HTTPS origin, and proxy requests and WebSocket upgrades. Configure a proxy idle timeout longer than the server heartbeat and apply request limits at the edge. CNox uses the same endpoint for TLS verification and invitation links through its configured public origin.

## Storage operations

Use these commands with the server stopped. Protect backups as you protect the live data directory. Snapshots and journals can contain notification content and credential digests. The backup command includes committed journal state in the destination snapshot.

```sh
cnox-server verify --data-dir /var/lib/cnox
cnox-server backup --data-dir /var/lib/cnox /secure/cnox-backup
cnox-server restore /secure/cnox-backup --data-dir /var/lib/cnox-restored
cnox-server compact --data-dir /var/lib/cnox-restored
```

Backup and restore require a destination without a snapshot. Restoring an earlier snapshot rolls back sequence numbers, credentials and revocations. Treat rollback as a coordinated recovery, including re-registering clients with state beyond the restored snapshot and reissuing affected credentials or invitations. Store backups on separate durable media.

## Standalone systemd server

Create an unprivileged `cnox` user and group, install the executable at `/usr/local/bin/cnox-server`, and install the [unit](../packaging/cnox-server.service) into `/etc/systemd/system`. Set `data_dir = "/var/lib/cnox"`, an external HTTPS origin and a loopback bind in `/etc/cnox/cnox.toml`. The service manager creates the state directory. Bootstrap keys as the CNox user. Start the unit after configuring the HTTPS reverse proxy.

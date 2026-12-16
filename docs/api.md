# REST API

All resource paths begin with `/api/v1`, except `/health` and `/ready`. Use JSON bodies and bearer credentials. Consult the [OpenAPI contract](openapi.yaml) for routes, authentication and fields.

The server provisions service keys offline:

```sh
cnox-server key-create --data-dir ./data --owner payments --scopes pools,notifications,management
cnox-server key-revoke --data-dir ./data --key-id key_EXAMPLE
```

The root operator chooses the owner namespace when provisioning a key. Sharing an owner namespace shares that tenant's resources. Endpoint scopes form coarse-grained roles.

Public endpoints include registration and server information. Registration returns a public string `device_id` and a secret `credential` once. Subsequent device requests use that credential. A device can inspect, update, rotate or delete its own registration. Service keys handle subscriptions through tenant-owned pools or authorized DMS enrollment.

List endpoints use optional `limit` (1–100) and `after`, with a `next` cursor when more results are available. IDs are sorted lexicographically within a snapshot. Mutations may move results between pages.

## Invitations and sending

Create a pool with an optional `invite` object or create invitations separately. Invitation responses contain `invite_id`, `invite_uri`, and `qr_svg`. Save the SVG to a file for display. Share invitations through a private channel. The desktop image importer accepts PNG/JPEG, so rasterize the SVG if importing an image. Device preview requests return provider and permission information before acceptance.

For notifications, specify `pool_id` or `pool_ids`. Targets can be `{"type":"all"}`, `{"type":"devices","device_ids":["dev_EXAMPLE"]}` or `{"type":"platform","platform":"linux"}`. For multi-pool delivery a device receives one notification attributed to the first matching pool by pool ID. Notification updates currently accept title, description and priority. Use `Idempotency-Key` for notification POST retries. Reusing it for a different payload returns 409. Separate requests can use a `deduplication_key` for active notifications with matching pool sets.

## Management

Create a service with permissions such as `devices.list`, `pools.assign`, `pools.remove` and `config.sync`. The service owner issues an enrollment invitation at `POST /management/services/{id}/enroll`. A device posts the invitation to `/management/preview` and, once accepted by its user, to `/management/enroll`. Write its desired subscription state to `PUT /management/services/{id}/devices/{device_id}/config`. Use a strictly increasing `config_version` for each change. Write the same version with identical content to retry. The GET endpoint returns the applied server version and the highest device-acknowledged version.

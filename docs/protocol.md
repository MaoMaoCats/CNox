# WebSocket protocol v1

Connect to `/ws/v1/device` or `/ws/v1/service` over WSS. Explicit development mode permits WS on a loopback origin. Frames are UTF-8 JSON and limited to 64 KiB. The client starts with:

```json
{"v":1,"op":"auth","data":{"credential":"DEVICE_OR_SERVICE_CREDENTIAL"}}
```

The server returns `auth.ok` with the configured heartbeat, or `auth.error` and closes. Device credentials are separate from service credentials. Service connections require the `notifications` scope. Respond to WebSocket ping frames with the echoed payload in a pong.

## Device traffic

Server events contain `seq` and `data`. In sequence order, persist each event and acknowledge its exact sequence:

```json
{"v":1,"op":"event.ack","seq":42}
```

The server accepts `notification.ack` and `config.ack` as equivalent operations. It replays outstanding events after reauthentication. Acknowledgements are valid only for events sent on that live session. Another connection for the same device supersedes the older session. Device operations return `result`, containing `request_op`, `ok`, and either `result` or `error`.

| Event | Device behavior |
|---|---|
| `notification.deliver`, `notification.update` | Process notification ID, pool ID and expiry with the embedded content. |
| `notification.revoke` | Cancel the native notification if available and remove local content. |
| `pool.disconnected` | Remove the pool's local notification history and actions. |
| `config.sync` | Apply versioned service subscription additions and removals. |
| `config.revoked` | Remove local management state. |
| `notification.action.result` | Record the service result against the notification and button. |

Use `notification.read` with `data.notification_id` for a read receipt. Use `notification.action` with `notification_id` and `button_id` when invoking a callback. The server derives callback data from the original notification, checks current membership and expiry, and allows one invocation per notification/device/button. `ping` and `session.resume` return a success result. Resumption uses the durable outbox through the normal authenticated handshake.

## Service traffic

Send `notification.send` with the same payload as the REST API. For an optional deduplication header equivalent include `data.idempotency_key`. When the server sends `notification.action`, use `event_id` as the idempotency key for your own side effect. Unanswered callbacks may replay on reconnect or arrive on multiple same-tenant service sessions.

```json
{"v":1,"op":"notification.action.result","data":{"event_id":"evt_EXAMPLE","ok":true,"message":"Retry initiated"}}
```

The alpha callback timeout is five minutes or the notification expiry, whichever comes first. A repeated result returns the existing completion status. Maintain a durable processed-events index in your integration if actions can trigger external side effects.

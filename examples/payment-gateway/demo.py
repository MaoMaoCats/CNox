#!/usr/bin/env python3
"""Run in an isolated tenant using Python 3.11+ and websockets."""
import asyncio
import json
import os
from pathlib import Path
from urllib.parse import urlsplit, urlunsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener
import uuid

import websockets


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, request, *args, **kwargs):
        return None


ORIGIN = urlsplit(os.environ["CNOX_SERVER"])
API_KEY = os.environ["CNOX_API_KEY"]
if (ORIGIN.scheme != "https" and not (
    ORIGIN.scheme == "http" and ORIGIN.hostname in {"127.0.0.1", "::1", "localhost"}
    and os.environ.get("CNOX_INSECURE_LOCAL") == "1"
)) or ORIGIN.username or ORIGIN.password or ORIGIN.path not in {"", "/"} or ORIGIN.query or ORIGIN.fragment:
    raise ValueError("Set CNOX_SERVER to a trusted HTTPS origin")
HTTP = build_opener(NoRedirect())


def request(method, path, body=None, key=None):
    headers = {"Authorization": f"Bearer {API_KEY}", "Content-Type": "application/json"}
    if key:
        headers["Idempotency-Key"] = key
    url = urlunsplit((ORIGIN.scheme, ORIGIN.netloc, "/api/v1" + path, "", ""))
    data = None if body is None else json.dumps(body).encode()
    with HTTP.open(Request(url, method=method, data=data, headers=headers), timeout=20) as response:
        return json.load(response)


def envelope(op, data):
    return json.dumps({"v": 1, "op": op, "data": data})


async def main():
    result = request("POST", "/pools", {"name": "Payment gateway", "invite": {"max_uses": 1}})
    pool = result["pool_id"]
    with Path("payment-invite.svg").open("x", encoding="utf-8") as image:
        image.write(result["qr_svg"])
    print(f"Use payment-invite.svg or invitation ID {result['invite_id']} to join.")
    input("Press Enter after the test device has joined and started listening. ")
    devices = request("GET", f"/pools/{pool}/devices")["devices"]
    if len(devices) != 1:
        raise ValueError("This demo expects exactly one test device")
    device = devices[0]["device_id"]

    scheme = "wss" if ORIGIN.scheme == "https" else "ws"
    endpoint = urlunsplit((scheme, ORIGIN.netloc, "/ws/v1/service", "", ""))
    async with websockets.connect(endpoint) as socket:
        await socket.send(envelope("auth", {"credential": API_KEY}))
        if json.loads(await socket.recv())["op"] != "auth.ok":
            raise RuntimeError("Service authentication failed")
        accepted = request("POST", "/notifications", {
            "pool_id": pool,
            "title": "Payment timeout",
            "description": "The demo gateway did not respond",
            "targets": {"type": "devices", "device_ids": [device]},
            "buttons": [{"type": "callback", "id": "retry", "text": "Retry",
                         "callback_id": "demo_gateway_retry"}],
        }, key=f"sample-{uuid.uuid4()}")
        notice = accepted["notification_id"]
        print("Click Retry on the CNox notification within 120 seconds.")
        async with asyncio.timeout(120):
            async for frame in socket:
                event = json.loads(frame)
                if event["op"] != "notification.action" or event["data"]["notification_id"] != notice:
                    continue
                await socket.send(envelope("notification.action.result", {
                    "event_id": event["data"]["event_id"], "ok": True, "message": "Demo retry acknowledged",
                }))
                break
        request("DELETE", f"/notifications/{notice}")
        request("DELETE", f"/pools/{pool}/devices/{device}", {"reason": "Demo complete"})

    permissions = ["devices.list", "pools.assign", "pools.remove", "config.sync"]
    service = request("POST", "/management/services", {"name": "Payments fleet", "permissions": permissions})["service_id"]
    enroll = request("POST", f"/management/services/{service}/enroll", {})
    print(f"Enroll the test device using {enroll['invite_uri']}")
    input("Press Enter after enrollment. ")
    request("PUT", f"/management/services/{service}/devices/{device}/config", {
        "config_version": 1, "pools": [{"pool_id": pool}], "groups": ["test"],
    })
    print("Managed configuration submitted; inspect the device config for acknowledgement.")


if __name__ == "__main__":
    asyncio.run(main())

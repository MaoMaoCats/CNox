// Node.js 22+ provides fetch and WebSocket.
const origin = new URL(process.env.CNOX_SERVER);
const credential = process.env.CNOX_API_KEY;
const pool = process.env.CNOX_POOL_ID;
if (origin.protocol !== "https:" || !credential || !pool) {
  throw new Error("Set CNOX_SERVER (HTTPS), CNOX_API_KEY and CNOX_POOL_ID");
}
const endpoint = new URL("/ws/v1/service", origin);
endpoint.protocol = "wss:";
const service = new WebSocket(endpoint);
const envelope = (op, data) => JSON.stringify({ v: 1, op, data });

service.addEventListener("open", () => service.send(envelope("auth", { credential })));
service.addEventListener("message", ({ data }) => {
  const event = JSON.parse(data);
  if (event.v !== 1) return;
  if (event.op === "auth.ok") {
    service.send(envelope("notification.send", {
      pool_id: pool,
      title: "Node integration test",
      buttons: [{ type: "callback", id: "confirm", text: "Confirm", callback_id: "confirm_test" }],
    }));
  }
  if (event.op === "notification.action") {
    service.send(envelope("notification.action.result", {
      event_id: event.data.event_id, ok: true, message: "Confirmation received",
    }));
  }
});
service.addEventListener("close", () => { process.exitCode = 1; });

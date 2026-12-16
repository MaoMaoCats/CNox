# Integration examples

- **Bash/cURL**. Set `CNOX_SERVER` and `CNOX_API_KEY`, then pipe a notification JSON body into [send.sh](send.sh).
- **JavaScript**. Add `CNOX_POOL_ID` for a pool with a test device and run `node examples/service.mjs`. The script sends a test notification via WSS and answers its callback.
- **Python**. Install `websockets` into a virtual environment and run `python examples/payment-gateway/demo.py`. Use a dedicated test tenant with all three scopes. The script walks through QR invitation, targeted delivery, callback result, revocation, forced removal and DMS reassignment.
- **Rust**. Run `cargo run -p cnox-sdk --example service` with `CNOX_SERVER`, `CNOX_API_KEY` and `CNOX_POOL_ID`. The example sends a targeted-pool notification and responds to one callback.

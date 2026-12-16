# Threat model

## Trust boundaries

The self-hosting operator controls CNox, the reverse proxy, the data volume and the operating system. Each external integration belongs to a service tenant. Devices can subscribe only through an invitation or an explicitly accepted management service. A registered device remains an untrusted network peer. Another app running as the same desktop user is within the local trust boundary.

## Implemented controls

- Bearer access across public networks uses HTTPS/WSS termination at a trusted proxy. The Rust SDK follows no HTTP redirects and permits cleartext only when enabled for a loopback origin. Credentials travel in the HTTP Authorization header or WebSocket authentication frame.
- Credentials use 256 random bits. The server stores SHA-256 digests. API keys have independent `pools`, `notifications`, and `management` scopes and an owner namespace. Keys with the same owner and scope share access. Device credential rotation invalidates the previous credential.
- Device registrations and invitation redemption have process-wide rate limits. Invitations expire and are usage-limited. QR invitations contain a second high-entropy token. A pool that offers a numeric code retains that code's smaller guessing space until it expires or is revoked.
- Pool access checks apply to notifications, callback invocation, management assignment and delivery queries. Callback events have stable IDs to deduplicate retries. The service result is accepted only from an authenticated notifications key for the sending tenant.
- Link actions accept HTTP and HTTPS URLs without embedded user credentials. Dialogs use plain text. Linux escapes notification body markup where the desktop advertises markup support. The server does not fetch remote icons or image URLs.
- Request and frame sizes, connection counts, in-flight REST work, queue lengths and snapshot size have bounds. Logging excludes bearer credentials and notification bodies. The server emits a structured membership removal event through tracing.
- On Unix new storage directories are created with private permissions. Android keeps state in app-private, non-backed-up storage. Desktop credentials live in the local CNox snapshot under the user data directory. Use OS account permissions and volume encryption for local protection.

## Residual risk

This alpha has no independent security review. Rate buckets are shared, so abuse can cause legitimate requests to receive 429. A trusted reverse proxy can add per-source limits and stronger tenant quotas. The server journals mutations and applies global capacity limits to snapshot and journal storage. Size-bounded data can still cause expensive fan-out or frequent writes. Use restrictive filesystem permissions for existing volumes and backups, and keep the backend unreachable from untrusted networks. Android and desktop storage do not yet use platform secret stores. Audit coverage is partial.

Revocation cancels available native notifications and removes client-stored content when the device synchronizes. Users may have already read or copied content. Linux native removal and action routing depend on the running notification session and its capabilities.

For the transport and REST guidance used here, see the [OWASP REST Security Cheat Sheet](https://cheatsheetseries.owasp.org/cheatsheets/REST_Security_Cheat_Sheet.html).

The desktop accessibility stack currently pulls three packages marked unmaintained by RustSec. The audit reported no vulnerability errors. See [RUSTSEC-2026-0370](https://rustsec.org/advisories/RUSTSEC-2026-0370.html), [RUSTSEC-2026-0371](https://rustsec.org/advisories/RUSTSEC-2026-0371.html), and [RUSTSEC-2026-0372](https://rustsec.org/advisories/RUSTSEC-2026-0372.html).

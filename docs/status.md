# Implementation status

CNox 0.1.0-alpha has an operational single-node core. The workspace's original specification is broader than this release.

| Area | Current status |
|---|---|
| Server and storage | REST and JSON WebSockets, service scopes, pool invitations, bounded queues, a checksummed journal, atomic checkpoints, backup and restore. Rolling backups and general schema migrations remain open. |
| Interactions | Server-side callback deduplication and results, read and delivery receipts, update, unsend and pool removal. The client persists queued actions and reports callback status in history. Callback timeouts are currently fixed. |
| Management | Consent-based enrollment, tenant-owned subscriptions, groups, configuration versions and acknowledgements. Cross-server delegation, policy evaluation and special management notifications remain open. |
| Desktop | Shared Rust GUI and commands for registration, profile, joining, searching and receiving notifications. Linux uses desktop D-Bus and Windows uses WinRT. System tray, OS secret storage and full preference controls remain open. |
| Android | Native app with permission onboarding, preview/accept, QR import and delegated capture, selectable text and a user-started foreground receiver. Network-change listeners, battery modes, full history and settings UI and multi-server support remain open. |
| Integration | REST, WebSocket, SDK, examples and CI workflows. Outgoing webhooks, compact binary transport and some optional operations remain open. |
| Security and performance | Local lifecycle, corruption and isolation tests, source review and dependency auditing. Real-device behavior, over-the-air TLS cost, idle resource usage, battery measurements and 10,000-device load testing are separate validation work. |

## Local verification

- Exercised registration, delivery and unsend against KDE Plasma's Freedesktop notification service. Plasma emitted `NotificationClosed` for the revoked notification.
- Installed the Android debug APK on an API 35 x86-64 emulator. Verified the permission gate, home screen and a JNI profile request.
- Cross-built the Windows executables and installer. The Windows client parsed commands under Wine. Native Windows toast behavior needs a Windows desktop test.
- Started the server container in isolation and received a successful readiness response. Local artifacts include an x86-64 image archive, Linux DEB and RPM packages, Windows executables and installer, and the Android debug APK, unsigned release APK and AAB.
- Verified snapshot backup, restore, compaction and restore-overwrite protection.
- Opened the Linux desktop window in an isolated X11 session and verified that a delivered notification appeared in Activity and in persisted history.
- Verified TLS certificate validation, HTTPS REST requests, and WSS authentication, delivery and acknowledgement through Caddy.

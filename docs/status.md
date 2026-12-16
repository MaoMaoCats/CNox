# Implementation status

CNox 0.1.0-alpha has an operational single-node core. The workspace's original specification is broader than this release.

| Area | Current status |
|---|---|
| Server and storage | REST and JSON WebSockets, service scopes, pool invitations, bounded delivery queues, snapshots, backup and restore. Each commit rewrites the snapshot. A WAL, migrations and rolling backups remain open. |
| Interactions | Server-side callback deduplication and results, read and delivery receipts, update, unsend and pool removal. The client persists queued actions and reports callback status in history. Callback timeouts are currently fixed. |
| Management | Consent-based enrollment, tenant-owned subscriptions, groups, configuration versions and acknowledgements. Cross-server delegation, policy evaluation and special management notifications remain open. |
| Desktop | Rust commands for registration, profile, joining, searching and receiving notifications. Linux uses desktop D-Bus and Windows uses WinRT. A shared GUI, system tray, OS secret storage and full preference controls remain open. |
| Android | Native app with permission onboarding, preview/accept, QR import and delegated capture, selectable text and a user-started foreground receiver. Network-change listeners, battery modes, full history and settings UI, theme switching and multi-server support remain open. |
| Integration | REST, WebSocket, SDK, examples and CI workflows. Outgoing webhooks, compact binary transport and some optional operations remain open. |
| Security and performance | Local lifecycle, corruption and isolation tests, source review and dependency auditing. Real-device behavior, over-the-air TLS cost, idle resource usage, battery measurements and 10,000-device load testing are separate validation work. |

# Contributing

Use the checked-in Rust toolchain and lockfile. Run formatting, Clippy and workspace tests before opening a pull request. Add integration coverage for changes in multi-tenant access, persisted state transitions or client replay. Keep test credentials ephemeral and keep state directories out of Git.

Run platform-specific smoke tests on the target operating system for changes in notification presentation, removal or interaction. Document which checks use a simulated device. The [performance notes](docs/performance.md) include the repeatable delivery measurement.

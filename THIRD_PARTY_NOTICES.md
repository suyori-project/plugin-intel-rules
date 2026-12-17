# Third-Party Notices

`suyori-project/plugin-intel-rules` is licensed under `AGPL-3.0-or-later`.

Key upstream dependencies (audited via `deny.toml` and `cargo-deny` in CI):
- `suyori-contracts`, `suyori-plugin-sdk` (`MIT OR Apache-2.0`) — Suyori v1 Protobuf/ConnectRPC contracts and plugin runtime helpers
- `regex` (`MIT OR Apache-2.0`) — Linear-time regular expression evaluation
- `serde`, `serde_json` (`MIT OR Apache-2.0`) — Declarative rule pack deserialization
- `serde_norway` (`MIT OR Apache-2.0`) — Maintained YAML deserialization
- `sha2` (`MIT OR Apache-2.0`) — Deterministic fallback revision hashing for rule packs
- `tokio`, `tracing`, `tracing-subscriber` (`MIT`) — Async runtime and structured logging
- `thiserror` (`MIT OR Apache-2.0`) — Error derivation

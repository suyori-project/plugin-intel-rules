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
- `httpdate`, `reqwest` (`MIT OR Apache-2.0`) — HTTP retry dates and conditional downloads
- `rustls` (`Apache-2.0 OR ISC OR MIT`) and `webpki-roots` (`CDLA-Permissive-2.0`) — HTTPS and root certificates
- `tempfile` (`MIT OR Apache-2.0`) — Atomic replacement of cached documents

The outbound address checks in `src/refresh/policy.rs` adapt the [Suyori mapping plugin's HTTPS policy](https://github.com/suyori-project/plugin-mapping-ids/blob/f3dfc6cc639f710d77c3dc684cedfd88076f3797/src/refresh/policy.rs) under `AGPL-3.0-or-later`. The bundled rules and score hints are original Suyori configurations.

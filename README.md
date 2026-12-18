# Suyori Declarative Release Intelligence Rules Plugin

Official declarative release scoring rule-pack loader plugin for [Suyori](https://github.com/suyori-project), licensed under `AGPL-3.0-or-later`.

`suyori-plugin-intel-rules` implements the Suyori v1 `ReleaseIntelligencePluginService` contract across `Anime`, `Show`, and `Movie` domains. It loads operator-supplied YAML or JSON rule packs from disk with strict schema validation (`deny_unknown_fields`) and evaluates each `ReleaseCandidate` against linear-time regular expression and attribute rules—matching explicit candidate attributes and falling back to deterministic release-title inference (`container`, `video_codec`, `resolution`, `release_group`, `source`, `hdr`, `dual_audio`, `audio_codec`, `bit_depth`)—to produce structured `CandidateSignal` annotations. Final release ranking remains strictly in Suyori Core.

## Configuration

The standalone binary listens on `SUYORI_LISTEN_ADDR` (default `0.0.0.0:8081`), serves `GET /healthz` alongside ConnectRPC/gRPC procedures, and requires no outbound network access:

| Variable | Default | Description |
| --- | --- | --- |
| `SUYORI_LISTEN_ADDR` | `0.0.0.0:8081` | Bind address for HTTP `/healthz` and ConnectRPC/gRPC traffic |
| `SUYORI_RULE_PACKS_DIR` / `RULE_PACKS_DIR` | *(unset — no packs loaded)* | Directory containing declarative `.yaml`, `.yml`, or `.json` rule pack files |
| `SUYORI_RULE_PACK_PATHS` / `RULE_PACK_PATHS` | *(unset)* | Optional comma- or colon-separated list of explicit rule pack file paths |

## Documentation & Contracts

- Operator setup and plugin guides: [`suyori-project/docs`](https://github.com/suyori-project/docs)
- API and plugin wire contracts: [`suyori-project/contracts`](https://github.com/suyori-project/contracts)
- Contribution guidelines: [`CONTRIBUTING.md`](https://github.com/suyori-project/.github/blob/main/CONTRIBUTING.md)

## Building and Testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

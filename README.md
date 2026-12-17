# Suyori Declarative Release Intelligence Rules Plugin

Official declarative release scoring rule-pack loader plugin for [Suyori](https://github.com/suyori-project), licensed under `AGPL-3.0-or-later`.

`suyori-plugin-intel-rules` implements the Suyori v1 `ReleaseIntelligencePluginService` contract across `Anime`, `Show`, and `Movie` domains. It loads operator-supplied YAML or JSON rule packs from disk and evaluates each `ReleaseCandidate` against linear-time regular expression and attribute rules to produce structured `CandidateSignal` annotations (tier, score delta hint, badges, and metadata). Final release ranking remains strictly in Suyori Core.

## Configuration

The standalone binary listens on `SUYORI_LISTEN_ADDR` (default `0.0.0.0:8081`) and requires no outbound network access:

| Variable | Default | Description |
| --- | --- | --- |
| `SUYORI_LISTEN_ADDR` | `0.0.0.0:8081` | Bind address for ConnectRPC/gRPC traffic |
| `SUYORI_RULE_PACKS_DIR` | *(unset — no packs loaded)* | Directory containing declarative `.yaml`, `.yml`, or `.json` rule pack files |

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

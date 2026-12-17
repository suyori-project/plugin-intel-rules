# Repository Instructions (`plugin-intel-rules`)

## Scope
Official Suyori `ReleaseIntelligencePluginService` implementation (`AGPL-3.0-or-later`) for evaluating operator-supplied declarative YAML/JSON rule packs across `Anime`, `Show`, and `Movie`.

## Architectural Rules
- Thin mediator only: load declarative rule packs and emit structured `CandidateSignal` annotations. Core owns candidate ranking, tie-breaking, and playback selection.
- Use `serde_norway` for YAML and `serde_json` for JSON—never `serde_yml`.
- Use bounded linear-time `regex::RegexBuilder` compilation at pack load time.
- Keep `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, and zero `.unwrap()` / `.expect()` in library and binary code.
- Expose both `pub fn build_router(config: IntelRulesConfig) -> Router` for in-process hosting (`plugin-runner`) and the standalone `suyori-plugin-intel-rules` binary.
- Remain strictly protocol-generic and public-safe: never mention or ship fixtures referencing private plugins, unofficial sites, or commercial debrid providers.

## Validation
Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --locked`, `cargo-deny check`, and `gitleaks` before committing with `git commit -S`.

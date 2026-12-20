# Suyori release intelligence rules

This plugin describes the quality and compatibility of release candidates for [Suyori](https://github.com/suyori-project). It sends Core the candidate ID, matching signals, badges, score hints and rule revisions. Core decides how to rank the candidates and which one to play.

## Bundled rules

The standalone service works offline with these defaults.

| Pack | Domain | Signals |
| --- | --- | --- |
| [anime-quality](packs/anime-quality.yaml) | Anime | Source, resolution, audio, dual audio and release groups |
| [movies-trash](packs/movies-trash.yaml) | Movie | Source, resolution, HDR, audio and release groups |
| [shows-trash](packs/shows-trash.yaml) | Show | Source, resolution, HDR, audio and release groups |
| [tv-safe-compat](packs/tv-safe-compat.yaml) | Show | Common TV codec combinations and low-quality captures |

The scores are Suyori preferences. They can be replaced with your own. An anime movie uses the Anime pack. Candidates without a domain receive no domain-specific signals. Explicit candidate attributes take priority over title inference. Missing HDR information does not imply SDR, and an Atmos label alone does not establish a lossless audio track.

## Using your own rules

Mount a directory of YAML or JSON files read-only and set `RULE_PACKS_DIR` to the mount path. Providing files, URLs or inline rules replaces the defaults. To combine custom rules with selected defaults, name the defaults in `RULES_PACK_BUNDLES`. Every pack must have a distinct ID.

```yaml
pack_id: home-tv
name: Living room TV
domain: show
rules:
  - signal_key: avc_hd
    required_attributes:
      video_codec: h264
    attribute_choices:
      resolution: ["720p", "1080p"]
    badges: ["HD AVC"]
    score_delta_hint: 5
```

Each rule has a unique signal key within the pack. All required attributes and each set of choices must match. Title filters support `match_all_regex`, `match_any_regex` and `exclude_regex`. Exclusions take precedence. The loader rejects unknown fields and reserves `pack_id` and `pack_revision` in signal metadata.

`ListRulePacks` reports the loaded revisions. `FetchRulePack` returns the source bytes. By default the revision is the SHA-256 digest of those bytes. If you specify a revision, change it whenever you edit the file.

## Standalone settings

| Variable | Purpose |
| --- | --- |
| `SUYORI_LISTEN_ADDR` | Bind address for ConnectRPC and `GET /healthz`, default `0.0.0.0:8081` |
| `RULE_PACKS_DIR` | Directory of `.yaml`, `.yml` and `.json` files |
| `RULES_PACK_PATHS` | Explicit local paths separated by commas or colons. `RULE_PACK_PATHS` is also accepted. |
| `RULES_PACK_BUNDLES` | Comma-separated bundled pack IDs |
| `RULES_PACK_URLS` | Up to eight comma-separated public HTTPS URLs |
| `RULES_PACK_CACHE_DIR` | Separate writable directory for verified remote documents. Omit for memory-only caching. |
| `RULES_PACK_REFRESH_SECONDS` | Time between refreshes in seconds, default 900, range 1 to 31536000 |

The directory also accepts `SUYORI_RULE_PACKS_DIR`. Other pack settings accept the corresponding `SUYORI_RULE_PACK_` prefix, for example `SUYORI_RULE_PACK_PATHS`.

Use trusted public HTTPS hosts on port 443. The loader rejects credentials, queries, redirects, IP literals and non-public addresses. Append `#sha256=` followed by 64 hexadecimal digits to pin a remote document. The loader revalidates ETags and honors retry delays for HTTP 429 and 503 responses.

A malformed refresh leaves the previous snapshot in service with degraded health. After a restart, a valid cache can serve requests during an outage. If no valid rules are available, health is unhealthy and analysis returns `UNAVAILABLE`. Invalid local files prevent standalone startup.

The loader accepts up to 32 packs of 512 KiB each, with a combined limit of 4 MiB. Each pack contains 1 to 256 rules. A snapshot can use up to 128 regular expressions of 4096 bytes each with bounded compilation.

## Verification

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
docker build -t local/rules:verify .
python3 scripts/check_container.py local/rules:verify
```

See the [plugin contracts](https://github.com/suyori-project/contracts), [operator guides](https://github.com/suyori-project/docs) and [contribution guidelines](https://github.com/suyori-project/.github/blob/main/CONTRIBUTING.md). Licensed under AGPL-3.0-or-later.

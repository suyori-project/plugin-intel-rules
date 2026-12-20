#!/usr/bin/env python3
"""Check the actual service image using the Connect JSON protocol."""

import argparse
import base64
import hashlib
import json
import subprocess
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.error import URLError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
INTEL = "suyori.plugin.v1.ReleaseIntelligencePluginService/"
BASE = "suyori.plugin.v1.PluginService/"


class Service:
    def __init__(self, origin):
        self.origin = origin

    def request(self, path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = Request(
            self.origin + "/" + path,
            data=data,
            headers={
                "Content-Type": "application/json",
                "Connect-Protocol-Version": "1",
            },
        )
        with urlopen(req, timeout=3) as resp:
            return json.load(resp)

    def ready(self, state="healthy"):
        for _ in range(100):
            try:
                if self.request("healthz")["state"] == state:
                    return
            except (URLError, OSError):
                pass
            time.sleep(0.15)
        raise AssertionError(f"service did not become {state}")

    def analyze(self, domain, candidates):
        return self.request(
            INTEL + "AnalyzeCandidates",
            {
                "media": {"canonicalId": "media", "domain": "MEDIA_DOMAIN_" + domain},
                "candidates": candidates,
            },
        ).get("signals", [])

    def list_packs(self):
        return self.request(INTEL + "ListRulePacks", {})["packs"]


def verify_bundles(service):
    assert service.request(BASE + "GetManifest", {})["manifest"]["id"] == "intel_rules"
    capabilities = service.request(INTEL + "GetReleaseIntelligenceCapabilities", {})[
        "capabilities"
    ]
    assert (
        capabilities["supportsRulePacks"]
        and capabilities["supportsCandidateAnnotations"]
    )
    packs = service.list_packs()
    assert [item["packId"] for item in packs] == [
        "anime-quality",
        "movies-trash",
        "shows-trash",
        "tv-safe-compat",
    ]
    for item in packs:
        name = item["packId"]
        result = service.request(INTEL + "FetchRulePack", {"packId": name})
        assert result["descriptor"] == item and result["format"] == "yaml"
        content = base64.b64decode(result["content"], validate=True)
        assert content == (ROOT / "packs" / f"{name}.yaml").read_bytes()
        assert "sha256:" + hashlib.sha256(content).hexdigest() == item["revision"]
    print("Verified manifest, capabilities and four byte-exact pack revisions")

    # Title and attributes observed from Prowlarr v1 with a controlled feed.
    show = {
        "candidateId": "s",
        "title": "Example.Series.S01E05.1080p.WEB-DL.DDP5.1.H.264-EXAMPLE",
        "attributes": {
            "prowlarr.categories": "5040,105040",
            "prowlarr.category_names": "TV/HD",
            "prowlarr.files": "3",
            "prowlarr.guid": "release-1",
        },
    }
    movie = {
        "candidateId": "m",
        "title": "Example.2160p.BluRay.REMUX.DV.TrueHD.7.1-FraMeSToR.mkv",
    }
    anime = {
        "candidateId": "a",
        "title": "[SCY] Example - 01 [1080p][Dual-Audio][FLAC].mkv",
    }
    for domain, cand, name, expected in [
        ("SHOW", show, "shows-trash", ["full_hd", "web_source", "enhanced_audio"]),
        (
            "MOVIE",
            movie,
            "movies-trash",
            [
                "ultra_hd",
                "remux_source",
                "dolby_vision",
                "lossless_audio",
                "group_tier_1",
            ],
        ),
        (
            "ANIME",
            anime,
            "anime-quality",
            ["full_hd", "lossless_audio", "dual_audio", "group_tier_1"],
        ),
    ]:
        signals = service.analyze(domain, [cand])
        assert signals == service.analyze(domain, [cand])
        assert all(s["candidateId"] == cand["candidateId"] for s in signals)
        assert [s["signalKey"] for s in signals] == expected, signals
        assert all(s["metadata"]["pack_id"] == name for s in signals)
    show["attributes"]["hdr_profile"] = "SDR"
    signals = service.analyze("SHOW", [show])
    assert signals[-1]["signalKey"] == "tv_avc_dolby"
    assert signals[-1]["metadata"]["pack_id"] == "tv-safe-compat"
    assert not service.analyze("UNSPECIFIED", [movie])
    print("Verified deterministic domain-separated signals and ID preservation")


def verify_local(service, file, restart):
    original = service.list_packs()
    assert len(original) == 1
    file.write_text("pack_id: bad\nunexpected: true\n")
    service.ready("degraded")
    assert service.list_packs() == original
    file.write_bytes((ROOT / "packs/shows-trash.yaml").read_bytes())
    service.ready()
    updated = service.list_packs()
    assert len(updated) == 1 and updated[0]["packId"] == "shows-trash"
    assert updated[0]["revision"] != original[0]["revision"]
    restart()
    service.ready()
    assert service.list_packs() == updated
    print("Verified invalid-update isolation, local recovery and restart")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", choices=("docker", "podman"), default="docker")
    parser.add_argument("image")
    args = parser.parse_args()

    def command(*cmd):
        return subprocess.check_output([args.engine, *cmd], text=True).strip()

    @contextmanager
    def start(*opts):
        cid = command(
            "run",
            "--detach",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--publish",
            "127.0.0.1::8081",
            *opts,
            args.image,
        )
        try:
            service = Service("")

            def connect():
                port = command("port", cid, "8081/tcp").split(":")[-1]
                service.origin = f"http://127.0.0.1:{int(port)}"
                service.ready()

            def restart():
                command("restart", "--time", "3", cid)
                connect()

            connect()
            yield service, restart
        finally:
            command("rm", "-f", cid)

    with start() as (service, restart):
        verify_bundles(service)
        restart()
        verify_bundles(service)

    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)
        path.chmod(0o755)
        file = path / "custom.yaml"
        file.write_bytes((ROOT / "packs/anime-quality.yaml").read_bytes())
        file.chmod(0o644)
        with start(
            "-v",
            f"{path}:/packs:ro",
            "-e",
            "RULES_PACK_PATHS=/packs/custom.yaml",
            "-e",
            "RULES_PACK_REFRESH_SECONDS=1",
        ) as (service, restart):
            verify_local(service, file, restart)


if __name__ == "__main__":
    main()

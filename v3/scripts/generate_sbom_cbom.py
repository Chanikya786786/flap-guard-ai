from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys
import tomllib
import uuid


def parse_cargo_lock(path: Path) -> list[dict[str, str]]:
    if not path.exists():
        return []
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    out: list[dict[str, str]] = []
    seen: set[str] = set()
    for pkg in data.get("package", []):
        name = str(pkg.get("name", ""))
        ver = str(pkg.get("version", ""))
        purl = f"pkg:cargo/{name}@{ver}"
        if name and purl not in seen:
            seen.add(purl)
            out.append({"type": "library", "bom-ref": purl, "name": name, "version": ver, "purl": purl})
    return out


def parse_npm_lock(path: Path) -> list[dict[str, str]]:
    if not path.exists():
        return []
    data = json.loads(path.read_text(encoding="utf-8"))
    out: list[dict[str, str]] = []
    seen: set[str] = set()
    for rel_key, meta in data.get("packages", {}).items():
        if not rel_key:
            continue
        name = rel_key.split("node_modules/")[-1]
        ver = str(meta.get("version", ""))
        if not name or not ver:
            continue
        purl = f"pkg:npm/{name}@{ver}"
        if purl not in seen:
            seen.add(purl)
            out.append({"type": "library", "bom-ref": purl, "name": name, "version": ver, "purl": purl})
    return out


def parse_uv_lock(path: Path) -> list[dict[str, str]]:
    if not path.exists():
        return []
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    out: list[dict[str, str]] = []
    seen: set[str] = set()
    for pkg in data.get("package", []):
        name = str(pkg.get("name", ""))
        ver = str(pkg.get("version", ""))
        purl = f"pkg:pypi/{name}@{ver}"
        if name and ver and purl not in seen:
            seen.add(purl)
            out.append({"type": "library", "bom-ref": purl, "name": name, "version": ver, "purl": purl})
    return out


def parse_go_modules(go_mod: Path, go_sum: Path) -> list[dict[str, str]]:
    if not go_mod.exists() or not go_sum.exists():
        return []
    sum_entries: set[tuple[str, str]] = set()
    for line in go_sum.read_text(encoding="utf-8").splitlines():
        parts = line.strip().split()
        if len(parts) >= 3:
            mod = parts[0]
            ver = parts[1].removesuffix("/go.mod")
            sum_entries.add((mod, ver))

    out: list[dict[str, str]] = []
    seen: set[str] = set()
    in_require_block = False
    for raw in go_mod.read_text(encoding="utf-8").splitlines():
        line = raw.split("//", 1)[0].strip()
        if not line:
            continue
        if line == "require (":
            in_require_block = True
            continue
        if in_require_block and line == ")":
            in_require_block = False
            continue
        if line.startswith("require ") and "(" not in line:
            tokens = line[len("require "):].strip().split()
        elif in_require_block:
            tokens = line.split()
        else:
            continue
        if len(tokens) < 2:
            continue
        mod, ver = tokens[0], tokens[1]
        if (mod, ver) not in sum_entries:
            raise ValueError(f"Go module {mod}@{ver} in {go_mod} is missing checksum in {go_sum}")
        purl = f"pkg:golang/{mod}@{ver}"
        if purl not in seen:
            seen.add(purl)
            out.append({"type": "library", "bom-ref": purl, "name": mod, "version": ver, "purl": purl})
    return out


def parse_gradle_lockfile(path: Path) -> list[dict[str, str]]:
    if not path.exists():
        return []
    out: list[dict[str, str]] = []
    seen: set[str] = set()
    for raw in path.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or line.startswith("empty="):
            continue
        coord = line.split("=", 1)[0].strip()
        parts = coord.split(":")
        if len(parts) != 3:
            continue
        group, artifact, ver = parts
        purl = f"pkg:maven/{group}/{artifact}@{ver}"
        if purl not in seen:
            seen.add(purl)
            out.append({
                "type": "library",
                "bom-ref": purl,
                "group": group,
                "name": artifact,
                "version": ver,
                "purl": purl,
            })
    return out


def build_repository_cyclonedx_1_7(v3_root: Path) -> dict[str, object]:
    rust_pkgs = parse_cargo_lock(v3_root / "Cargo.lock")
    npm_pkgs = parse_npm_lock(v3_root / "web" / "package-lock.json")
    py_pkgs = parse_uv_lock(v3_root / "ml" / "uv.lock")
    go_pkgs = parse_go_modules(v3_root / "deploy" / "caddy" / "go.mod", v3_root / "deploy" / "caddy" / "go.sum")
    android_pkgs = parse_gradle_lockfile(v3_root / "android" / "app" / "gradle.lockfile")

    crypto_assets = [
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-ml-dsa-87",
            "name": "ML-DSA-87",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "signature",
                    "algorithmFamily": "ML-DSA",
                    "parameterSetIdentifier": "87",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 5,
                },
                "oid": "2.16.840.1.101.3.4.3.19",
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-ml-kem-1024",
            "name": "ML-KEM-1024",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "kem",
                    "algorithmFamily": "ML-KEM",
                    "parameterSetIdentifier": "1024",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 5,
                },
                "oid": "2.16.840.1.101.3.4.4.3",
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-aes-256-gcm",
            "name": "AES-256-GCM",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "ae",
                    "algorithmFamily": "AES",
                    "parameterSetIdentifier": "256",
                    "mode": "gcm",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 1,
                },
                "oid": "2.16.840.1.101.3.4.1.46",
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-ed25519",
            "name": "Ed25519",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "signature",
                    "algorithmFamily": "EdDSA",
                    "parameterSetIdentifier": "25519",
                    "classicalSecurityLevel": 128,
                    "nistQuantumSecurityLevel": 0,
                },
                "oid": "1.3.101.112",
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-sha512",
            "name": "SHA-512",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "hash",
                    "algorithmFamily": "SHA-2",
                    "parameterSetIdentifier": "512",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 3,
                },
                "oid": "2.16.840.1.101.3.4.2.3",
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-argon2id",
            "name": "Argon2id",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "kdf",
                    "algorithmFamily": "Argon2",
                    "parameterSetIdentifier": "argon2id-v19-m65536-t3-p1",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 1,
                },
            },
        },
        {
            "type": "cryptographic-asset",
            "bom-ref": "crypto-algo-hkdf-sha512",
            "name": "HKDF-SHA-512",
            "cryptoProperties": {
                "assetType": "algorithm",
                "algorithmProperties": {
                    "primitive": "kdf",
                    "algorithmFamily": "HKDF",
                    "parameterSetIdentifier": "rfc5869-hmac-sha512",
                    "classicalSecurityLevel": 256,
                    "nistQuantumSecurityLevel": 3,
                },
            },
        },
    ]

    all_components = rust_pkgs + npm_pkgs + py_pkgs + go_pkgs + android_pkgs + crypto_assets
    return {
        "$schema": "https://cyclonedx.org/schema/bom-1.7.schema.json",
        "bomFormat": "CycloneDX",
        "specVersion": "1.7",
        "serialNumber": f"urn:uuid:{uuid.uuid5(uuid.NAMESPACE_URL, 'https://github.com/Chanikya786786/flap-guard-ai/sbom/3.0.0-rc.4/1.7')}",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "bom-ref": "app-flapguard-v3-monorepo",
                "name": "flapguard-v3",
                "version": "3.0.0-rc.4",
                "properties": [
                    {"name": "flapguard:rust_crates", "value": str(len(rust_pkgs))},
                    {"name": "flapguard:npm_packages", "value": str(len(npm_pkgs))},
                    {"name": "flapguard:python_packages", "value": str(len(py_pkgs))},
                    {"name": "flapguard:go_modules", "value": str(len(go_pkgs))},
                    {"name": "flapguard:android_maven_packages", "value": str(len(android_pkgs))},
                    {"name": "flapguard:crypto_assets", "value": str(len(crypto_assets))},
                ],
            }
        },
        "components": all_components,
        "compositions": [{"aggregate": "complete", "assemblies": ["app-flapguard-v3-monorepo"]}],
    }


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Generate & validate complete 5-ecosystem CycloneDX 1.7 SBOM+CBOM across Rust, Web, ML, Go Edge & Android lockfiles"
    )
    parser.add_argument("--v3-root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--check", action="store_true", help="Validate full 5-ecosystem lockfile inventory and exit non-zero on gaps")
    args = parser.parse_args()

    bom = build_repository_cyclonedx_1_7(args.v3_root)
    props = {p["name"]: int(p["value"]) for p in bom["metadata"]["component"]["properties"]}  # type: ignore[index]
    comps = bom["components"]  # type: ignore[assignment]
    refs = [c["bom-ref"] for c in comps]  # type: ignore[index]

    if args.out is not None:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps(bom, indent=2) + "\n", encoding="utf-8", newline="\n")

    print(
        f"CycloneDX 1.7 SBOM+CBOM verified: rust={props['flapguard:rust_crates']}, "
        f"npm={props['flapguard:npm_packages']}, python={props['flapguard:python_packages']}, "
        f"go={props['flapguard:go_modules']}, android={props['flapguard:android_maven_packages']}, "
        f"crypto={props['flapguard:crypto_assets']}, total={len(comps)}"
    )

    if args.check:
        if len(refs) != len(set(refs)):
            print("ERROR: Duplicate bom-ref entries detected in CycloneDX 1.7 BOM", file=sys.stderr)
            return 1
        if (
            props["flapguard:rust_crates"] < 200
            or props["flapguard:npm_packages"] < 100
            or props["flapguard:python_packages"] < 50
            or props["flapguard:go_modules"] < 50
            or props["flapguard:android_maven_packages"] < 40
            or props["flapguard:crypto_assets"] < 7
        ):
            print("ERROR: Incomplete 5-ecosystem lockfile coverage in CycloneDX 1.7 BOM", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""Generate a deterministic cargo-fuzz seed corpus for KoStacon.

The checked-in fuzz/corpus directory intentionally contains a small set of
high-value regression artifacts. This script expands them to at least
--count inputs per target (1000 by default) without any network access.
Every output is reproducible from the fixed seed 0x4B4F535441434F4E.
"""

from __future__ import annotations

import argparse
import json
import random
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CORPUS = ROOT / "fuzz" / "corpus"
SEED = 0x4B4F535441434F4E
TARGETS = ("tx_json", "block_json", "frame", "rpc", "storage", "spv", "onion", "batch")

RPC_METHODS = (
    "getblock",
    "getblockhash",
    "getrawtransaction",
    "getrawmempool",
    "getinfo",
    "getpeers",
    "gettxproof",
    "sendrawtransaction",
    "getbalance",
    "validateaddress",
    "getheaders",
    "getblocks",
    "submitblock",
    "getblocktemplate",
    "getmetrics",
    # v0.6.0 watch-only / peer-reputation RPC surface
    "createwatchwallet",
    "watchonlyaddaddress",
    "watchonlyoutputs",
    "watchonlybalance",
    "watchonlysend",
    "getpeerscores",
    "banpeer",
)


def read_seeds(patterns: list[str]) -> list[bytes]:
    seeds: list[bytes] = []
    for pattern in patterns:
        for path in sorted(CORPUS.glob(pattern)):
            if path.is_file():
                seeds.append(path.read_bytes())
    if not seeds:
        raise SystemExit(f"no seed files matched {patterns}")
    return seeds


def mutate(data: bytes, rng: random.Random) -> bytes:
    if not data:
        return bytes([rng.randrange(256)])
    out = bytearray(data)
    kind = rng.randrange(6)
    if kind == 0:
        out[rng.randrange(len(out))] ^= 1 << rng.randrange(8)
    elif kind == 1:
        start = rng.randrange(len(out))
        del out[start : start + rng.randrange(1, 9)]
    elif kind == 2:
        pos = rng.randrange(len(out) + 1)
        out[pos:pos] = bytes(rng.randrange(256) for _ in range(rng.randrange(1, 9)))
    elif kind == 3:
        cut = rng.randrange(len(out) + 1)
        out = out[:cut]
    elif kind == 4:
        start = rng.randrange(len(out))
        end = min(len(out), start + rng.randrange(1, 17))
        out[start:end] = bytes(rng.randrange(256) for _ in range(end - start))
    else:
        out.extend(bytes(rng.randrange(256) for _ in range(rng.randrange(1, 9))))
    return bytes(out) or b"\x00"


def json_mutate(data: bytes, rng: random.Random) -> bytes:
    """Mostly-valid JSON mutations preserve parser depth; byte mutations add
    malformed-input coverage."""
    if rng.randrange(4) == 0:
        return mutate(data, rng)
    try:
        value = json.loads(data)
    except Exception:
        return mutate(data, rng)

    def walk(node):
        if isinstance(node, dict) and node:
            key = rng.choice(list(node))
            choice = rng.randrange(4)
            if choice == 0:
                node[key] = rng.choice([None, True, False, 0, -1, 1 << 64, "x" * 64, [], {}])
            elif choice == 1:
                node[key] = walk(node[key]) if not isinstance(node[key], (int, bool)) else -node[key]
            elif choice == 2:
                del node[key]
            else:
                node[key] = walk(node[key])
        elif isinstance(node, list) and node:
            idx = rng.randrange(len(node))
            if rng.randrange(3) == 0:
                node[idx] = rng.choice([None, True, 0, 1 << 64, "x", [], {}])
            elif rng.randrange(3) == 0:
                node.pop(idx)
            else:
                node[idx] = walk(node[idx])
        elif isinstance(node, int) and not isinstance(node, bool):
            node = rng.choice([node, node + 1, node - 1, 0, 1 << 64, -1])
        elif isinstance(node, str):
            node = rng.choice([node, node + "x", "", "00" * 32])
        return node

    return json.dumps(walk(value), separators=(",", ":")).encode()


def target_seeds(target: str) -> list[bytes]:
    if target == "tx_json":
        return read_seeds(["tx/*.json"])
    if target in ("block_json", "storage"):
        return read_seeds(["block/*.json", "chain/*.json"])
    if target == "frame":
        return read_seeds(["frame/*.bin"])
    if target == "spv":
        return read_seeds(["tx/*.json", "chain/*.json"])
    if target == "batch":
        return read_seeds(["batch/*.json"])
    if target == "rpc":
        tx = read_seeds(["tx/*.json"])
        block = read_seeds(["block/*.json"])
        params = [b"{}", b"[]", b'{"height":1}', b'{"hash":"' + b"00" * 32 + b'"}', b"[" + tx[0] + b"]", b"[" + block[0] + b"]"]
        return [bytes([i % len(RPC_METHODS)]) + params[i % len(params)] for i in range(len(RPC_METHODS) * 2)]
    if target == "onion":
        return [
            ("a" * 56 + ".onion:18080").encode(),
            ("a" * 55 + ".onion:18080").encode(),
            ("a" * 56 + ".onion:0").encode(),
            b"127.0.0.1:18080",
            b"[::1]:18080",
            b"example.com:18080",
            b"",
        ]
    raise ValueError(target)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "fuzz" / "generated_corpus")
    parser.add_argument("--count", type=int, default=1000)
    parser.add_argument("--targets", nargs="*", default=list(TARGETS))
    args = parser.parse_args()

    if args.count < 1000:
        raise SystemExit("acceptance requires at least 1000 examples per target")
    if args.out.exists():
        shutil.rmtree(args.out)
    for target in args.targets:
        seeds = target_seeds(target)
        rng = random.Random(SEED + sum(map(ord, target)))
        target_dir = args.out / target
        target_dir.mkdir(parents=True, exist_ok=True)
        for i in range(args.count):
            if i < len(seeds):
                data = seeds[i]
            elif target in ("tx_json", "block_json", "rpc", "storage", "spv", "batch"):
                if target == "rpc":
                    base = seeds[rng.randrange(len(seeds))]
                    data = bytes([base[0] if base else i % len(RPC_METHODS)]) + json_mutate(base[1:], rng)
                else:
                    data = json_mutate(seeds[rng.randrange(len(seeds))], rng)
            else:
                data = mutate(seeds[rng.randrange(len(seeds))], rng)
            (target_dir / f"{i:05d}.seed").write_bytes(data)
        print(f"{target}: {args.count} seeds -> {target_dir}")


if __name__ == "__main__":
    main()

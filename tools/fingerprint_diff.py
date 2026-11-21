#!/usr/bin/env python3
"""Compare two fingerprint.js JSON captures, including nested values."""

import argparse
import json
from pathlib import Path


def differences(before, after, path="$"):
    if isinstance(before, dict) and isinstance(after, dict):
        for key in sorted(before.keys() | after.keys()):
            child = f"{path}.{key}"
            if key not in before:
                yield {"kind": "added", "path": child, "after": after[key]}
            elif key not in after:
                yield {"kind": "removed", "path": child, "before": before[key]}
            else:
                yield from differences(before[key], after[key], child)
    elif type(before) is not type(after) or before != after:
        yield {"kind": "changed", "path": path, "before": before, "after": after}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    args = parser.parse_args()
    before = json.loads(args.before.read_text())
    after = json.loads(args.after.read_text())
    print(json.dumps(list(differences(before, after)), indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()

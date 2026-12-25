#!/usr/bin/env python3
"""The version on this branch must be higher than on the base branch.

The version is `[workspace.package].version` in Cargo.toml. A base without that file is older
than everything.
"""

import subprocess
import sys
import tomllib
from pathlib import Path


def version_of(cargo_toml: str) -> tuple[int, ...]:
    version = tomllib.loads(cargo_toml)["workspace"]["package"]["version"]
    parts = tuple(int(part) for part in version.split("."))
    if len(parts) != 3:
        raise ValueError(f"{version} is not MAJOR.MINOR.PATCH")
    return parts


def main() -> int:
    base = sys.argv[1]
    here = version_of(Path("Cargo.toml").read_text(encoding="utf-8"))
    # Fails when the base branch itself is not there.
    files = subprocess.run(
        ["git", "ls-tree", "--name-only", base], check=True, capture_output=True, text=True
    ).stdout.split()
    there = (0, 0, 0)
    if "Cargo.toml" in files:
        show = ["git", "show", f"{base}:Cargo.toml"]
        there = version_of(subprocess.run(show, check=True, capture_output=True, text=True).stdout)
    print(f"here {here}, {base} {there}")
    if here <= there:
        print(f"::error::the version {here} must be higher than {there} on {base}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

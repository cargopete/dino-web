#!/usr/bin/env python3
"""Downloads the typst binary a report's PDF is laid out with.

Typst draws the title page, the table of contents with page numbers, and the
equations. It is one static binary, so `deploy/release.sh` runs this rather
than an apt package. The binary lands in the repo's `.venv/bin` when that
exists, otherwise in `~/.local/bin`, or in the directory given as argv[1].
"""

import os
import platform
import subprocess
import sys
import tarfile
import tempfile
import urllib.request

VERSION = "0.13.1"

ASSETS = {
    ("linux", "x86_64"): "typst-x86_64-unknown-linux-musl",
    ("linux", "aarch64"): "typst-aarch64-unknown-linux-musl",
}


def destination():
    if len(sys.argv) > 1:
        os.makedirs(sys.argv[1], exist_ok=True)
        return sys.argv[1]
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    venv = os.path.join(root, ".venv", "bin")
    if os.path.isdir(venv):
        return venv
    home = os.path.join(os.path.expanduser("~"), ".local", "bin")
    os.makedirs(home, exist_ok=True)
    return home


def present(path):
    if not os.path.isfile(path) or not os.access(path, os.X_OK):
        return False
    done = subprocess.run([path, "--version"], capture_output=True, text=True, check=False)
    return VERSION in done.stdout


def main():
    dest = os.path.join(destination(), "typst")
    if present(dest):
        print(dest)
        return
    asset = ASSETS.get((platform.system().lower(), platform.machine()))
    if not asset:
        sys.exit(f"no typst build for {platform.system()} {platform.machine()}")
    url = f"https://github.com/typst/typst/releases/download/v{VERSION}/{asset}.tar.xz"
    with tempfile.TemporaryDirectory(prefix="dancho-typst-") as work:
        archive = os.path.join(work, "typst.tar.xz")
        urllib.request.urlretrieve(url, archive)
        with tarfile.open(archive) as tar:
            member = tar.getmember(f"{asset}/typst")
            member.name = "typst"
            try:
                tar.extract(member, work, filter="data")
            except TypeError:
                tar.extract(member, work)
        os.replace(os.path.join(work, "typst"), dest)
    os.chmod(dest, 0o755)
    if not present(dest):
        sys.exit(f"typst {VERSION} did not install at {dest}")
    print(dest)


if __name__ == "__main__":
    main()

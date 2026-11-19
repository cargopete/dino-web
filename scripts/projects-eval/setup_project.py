#!/usr/bin/env python3
"""Creates a project holding exactly the benchmark corpus and waits until every
file is processed. Prints the project id to pass to run_dancho.py.

    python3 scripts/projects-eval/setup_project.py --credentials qa-account.txt
"""

import argparse
import sys
import time

from common import Dancho, corpus, corpus_path, credentials


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--api", default="https://api.dancho.online")
    parser.add_argument("--origin", default="https://dancho.online")
    parser.add_argument("--credentials", help='file holding "username password"')
    parser.add_argument("--name", default="Projects benchmark")
    parser.add_argument("--project", help="add the corpus to this existing, empty project instead")
    args = parser.parse_args()

    client = Dancho(args.api, args.origin)
    client.login(*credentials(args.credentials))
    pid = args.project
    if not pid:
        status, project = client.call("POST", "/api/projects", {"name": args.name})
        if not 200 <= status < 300:
            raise SystemExit(f"creating the project failed: HTTP {status} {project}")
        pid = project["id"]
    print("project", pid, flush=True)
    for key in corpus():
        client.upload_to_project(pid, corpus_path(key))
        print("uploaded", key, flush=True)
    while True:
        _, p = client.call("GET", f"/api/projects/{pid}")
        files = p.get("files", [])
        print(time.strftime("%H:%M:%S"), [(f.get("name"), f.get("status"), f.get("progress")) for f in files], flush=True)
        if files and all(f.get("status") in ("ready", "failed") for f in files):
            break
        time.sleep(20)
    if any(f.get("status") == "failed" for f in files):
        sys.exit(1)
    print(pid)


if __name__ == "__main__":
    main()

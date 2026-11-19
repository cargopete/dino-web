#!/usr/bin/env python3
"""Creates a project holding exactly the benchmark corpus and waits until every
file is processed. Prints the project id to pass to run_dancho.py.

    python3 scripts/projects-eval/setup_project.py --credentials qa-account.txt [--questions questions-v2.json]
"""

import argparse
import os
import sys
import time

from common import Dancho, corpus_path, credentials, set_documents, use_questions


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--api", default="https://api.dancho.online")
    parser.add_argument("--origin", default="https://dancho.online")
    parser.add_argument("--credentials", help='file holding "username password"')
    parser.add_argument("--dev", action="store_true", help="the server runs with DANCHO_WEB_DEV_AUTH=1: no sign-in")
    parser.add_argument("--name", default="Projects benchmark")
    parser.add_argument("--project", help="add the corpus documents it lacks to this existing project instead")
    parser.add_argument("--questions", help="question set whose documents to upload (default questions.json, v1)")
    args = parser.parse_args()
    use_questions(args.questions)

    client = Dancho(args.api, args.origin)
    if not args.dev:
        client.login(*credentials(args.credentials))
    pid = args.project
    if not pid:
        status, project = client.call("POST", "/api/projects", {"name": args.name})
        if not 200 <= status < 300:
            raise SystemExit(f"creating the project failed: HTTP {status} {project}")
        pid = project["id"]
    print("project", pid, flush=True)
    _, existing = client.call("GET", f"/api/projects/{pid}")
    present = {f.get("name") for f in (existing or {}).get("files", [])}
    for key in set_documents():
        if os.path.basename(corpus_path(key)) in present:
            print("already there", key, flush=True)
            continue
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

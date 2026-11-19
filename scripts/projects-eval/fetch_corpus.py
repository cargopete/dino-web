#!/usr/bin/env python3
"""Downloads the corpus documents that are not committed into the cache
(scripts/projects-eval/.corpus, or $PROJECTS_EVAL_CACHE) and checks every
document against the hash in corpus.json."""

import os
import sys
import urllib.request

from common import CACHE, corpus, corpus_path, sha256


def main():
    os.makedirs(CACHE, exist_ok=True)
    bad = 0
    for key, doc in corpus().items():
        path = corpus_path(key)
        if not os.path.exists(path):
            print(f"downloading {doc['url']}", flush=True)
            req = urllib.request.Request(doc["url"], headers={"user-agent": "projects-eval/1.0"})
            with urllib.request.urlopen(req, timeout=600) as r, open(path + ".part", "wb") as f:
                while block := r.read(1 << 20):
                    f.write(block)
            os.replace(path + ".part", path)
        digest = sha256(path)
        ok = digest == doc["sha256"]
        bad += not ok
        print(f"{key}: {path} {'ok' if ok else 'HASH MISMATCH ' + digest}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()

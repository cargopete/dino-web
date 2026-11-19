#!/usr/bin/env python3
"""Downloads the corpus documents that are not committed into the cache
(scripts/projects-eval/.corpus, or $PROJECTS_EVAL_CACHE), cuts the documents
that are extracts out of their downloaded source, and checks every document
against the hash in corpus.json. Cutting needs PyMuPDF."""

import os
import sys
import urllib.request

from common import CACHE, corpus, corpus_path, sha256


def download(url, path):
    print(f"downloading {url}", flush=True)
    req = urllib.request.Request(url, headers={"user-agent": "projects-eval/1.0"})
    with urllib.request.urlopen(req, timeout=600) as r, open(path + ".part", "wb") as f:
        while block := r.read(1 << 20):
            f.write(block)
    os.replace(path + ".part", path)


def cut(source, first, last, path):
    import fitz

    with fitz.open(source) as src, fitz.open() as out:
        out.insert_pdf(src, from_page=first - 1, to_page=last - 1)
        out.save(path + ".part", garbage=3, deflate=True)
    os.replace(path + ".part", path)


def main():
    os.makedirs(CACHE, exist_ok=True)
    bad = 0
    for key, doc in corpus().items():
        path = corpus_path(key)
        if doc.get("extract_pages") and not os.path.exists(path):
            source = os.path.join(CACHE, doc["source_file"])
            if not os.path.exists(source):
                download(doc["url"], source)
            if sha256(source) != doc["source_sha256"]:
                print(f"{key}: {source} SOURCE HASH MISMATCH, OpenStax has republished it")
                bad += 1
                continue
            cut(source, *doc["extract_pages"], path)
        elif not os.path.exists(path):
            download(doc["url"], path)
        digest = sha256(path)
        ok = digest == doc["sha256"]
        bad += not ok
        print(f"{key}: {path} {'ok' if ok else 'HASH MISMATCH ' + digest}")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Prints a YouTube video's captions as JSON, for a project to keep as a source.

argv[1] is the video id. Prints {"title", "language", "lines": [{"start", "text"}]}
to stdout. Bulgarian captions are taken first, then English, then whatever the
video has, made by hand before generated. A failure is one line on stderr.
"""

import json
import sys
import urllib.parse
import urllib.request

from youtube_transcript_api import YouTubeTranscriptApi

WANTED = ["bg", "en"]


def title(video):
    query = urllib.parse.urlencode({"url": f"https://www.youtube.com/watch?v={video}", "format": "json"})
    try:
        with urllib.request.urlopen(f"https://www.youtube.com/oembed?{query}", timeout=15) as answer:
            return json.load(answer).get("title")
    except Exception:
        return None


def pick(listed):
    try:
        return listed.find_transcript(WANTED)
    except Exception:
        pass
    transcripts = list(listed)
    if not transcripts:
        raise LookupError("the video has no captions")
    return sorted(transcripts, key=lambda t: t.is_generated)[0]


def main():
    video = sys.argv[1]
    try:
        transcript = pick(YouTubeTranscriptApi().list(video))
        fetched = transcript.fetch()
    except Exception as error:
        message = str(error).strip().splitlines()
        print(message[0] if message else type(error).__name__, file=sys.stderr)
        return 1
    lines = [{"start": s.start, "text": s.text} for s in fetched.snippets]
    json.dump(
        {"title": title(video), "language": transcript.language_code, "lines": lines},
        sys.stdout,
        ensure_ascii=False,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())

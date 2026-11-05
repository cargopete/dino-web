#!/usr/bin/env python3
"""Builds the Sofia public transport database dancho reads timetables from.

Downloads Sofia Traffic's GTFS feed, or reads a zip given as argv[2], and
writes an SQLite file to argv[1], replacing the old one only once the new one
is complete. Standard library only.
"""

import csv
import io
import os
import sqlite3
import sys
import urllib.request
import zipfile

FEED = "https://gtfs.sofiatraffic.bg/api/v1/static"


def rows(feed, name):
    with feed.open(name) as raw:
        yield from csv.DictReader(io.TextIOWrapper(raw, encoding="utf-8-sig"))


def seconds(clock):
    # GTFS times run past 24:00 for trips that start the day before.
    h, m, s = (int(part) for part in clock.split(":"))
    return h * 3600 + m * 60 + s


def build(feed, out):
    db = sqlite3.connect(out)
    db.executescript(
        """
        PRAGMA journal_mode = OFF;
        PRAGMA synchronous = OFF;
        CREATE TABLE routes (route_id TEXT PRIMARY KEY, line TEXT NOT NULL, name TEXT NOT NULL, kind INTEGER);
        CREATE TABLE stops (stop_id TEXT PRIMARY KEY, code TEXT, name TEXT NOT NULL);
        CREATE TABLE trips (trip_id TEXT PRIMARY KEY, route_id TEXT NOT NULL, service_id TEXT NOT NULL, headsign TEXT NOT NULL);
        CREATE TABLE stop_times (trip_id TEXT NOT NULL, seq INTEGER NOT NULL, stop_id TEXT NOT NULL, departure INTEGER NOT NULL);
        CREATE TABLE service_dates (service_id TEXT NOT NULL, date TEXT NOT NULL);
        """
    )
    db.executemany(
        "INSERT INTO routes VALUES (?, ?, ?, ?)",
        (
            (r["route_id"], r["route_short_name"], r["route_long_name"], int(r["route_type"] or -1))
            for r in rows(feed, "routes.txt")
        ),
    )
    db.executemany(
        "INSERT INTO stops VALUES (?, ?, ?)",
        ((r["stop_id"], r["stop_code"], r["stop_name"]) for r in rows(feed, "stops.txt") if r["location_type"] in ("", "0")),
    )
    db.executemany(
        "INSERT INTO trips VALUES (?, ?, ?, ?)",
        ((r["trip_id"], r["route_id"], r["service_id"], r["trip_headsign"]) for r in rows(feed, "trips.txt")),
    )
    db.executemany(
        "INSERT INTO stop_times VALUES (?, ?, ?, ?)",
        (
            (r["trip_id"], int(r["stop_sequence"]), r["stop_id"], seconds(r["departure_time"] or r["arrival_time"]))
            for r in rows(feed, "stop_times.txt")
            if r["departure_time"] or r["arrival_time"]
        ),
    )
    # Exception type 1 adds a date; type 2 removes one, which a dates-only feed never needs.
    db.executemany(
        "INSERT INTO service_dates VALUES (?, ?)",
        ((r["service_id"], r["date"]) for r in rows(feed, "calendar_dates.txt") if r["exception_type"] == "1"),
    )
    db.executescript(
        """
        CREATE INDEX stop_times_by_stop ON stop_times (stop_id, departure);
        CREATE INDEX stop_times_by_trip ON stop_times (trip_id, seq);
        CREATE INDEX trips_by_route ON trips (route_id);
        CREATE INDEX service_dates_by_date ON service_dates (date, service_id);
        CREATE INDEX routes_by_line ON routes (line);
        """
    )
    db.commit()
    db.close()


def main():
    out = sys.argv[1]
    if len(sys.argv) > 2:
        source = open(sys.argv[2], "rb").read()
    else:
        request = urllib.request.Request(FEED, headers={"User-Agent": "dancho-web"})
        with urllib.request.urlopen(request, timeout=120) as response:
            source = response.read()
    partial = out + ".partial"
    if os.path.exists(partial):
        os.remove(partial)
    with zipfile.ZipFile(io.BytesIO(source)) as feed:
        build(feed, partial)
    os.replace(partial, out)


if __name__ == "__main__":
    main()

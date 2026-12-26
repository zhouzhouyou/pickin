"""Run with PYTHONPATH=python or import SQLiteCache in a CI job."""
import json
import sqlite3
import sys

from pickin import serve


class SQLiteCache:
    def __init__(self, path):
        self.db = sqlite3.connect(path)
        self.db.execute("""CREATE TABLE IF NOT EXISTS features (
            version TEXT, hash TEXT, value TEXT, PRIMARY KEY(version, hash))""")

    def get_many(self, version, hashes):
        marks = ",".join("?" for _ in hashes)
        rows = self.db.execute(
            f"SELECT hash, value FROM features WHERE version=? AND hash IN ({marks})",
            [version, *hashes])
        return {key: json.loads(value) for key, value in rows}

    def put_many(self, version, features):
        with self.db:
            self.db.executemany("INSERT OR REPLACE INTO features VALUES (?, ?, ?)",
                                ((version, k, json.dumps(v)) for k, v in features.items()))


if __name__ == "__main__":
    cache = SQLiteCache(sys.argv[1])
    try:
        serve(cache)
    finally:
        cache.db.close()

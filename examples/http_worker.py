"""Optional HTTP adapter for Python CI and --cache-worker (standard library)."""
import http.client
import json
import os
from urllib.parse import urlsplit

from pickin import serve


class HttpCache:
    """POST the worker protocol to one URL. Keep one connection per instance."""

    def __init__(self, url, headers=None, timeout=10):
        endpoint = urlsplit(url)
        client = {"http": http.client.HTTPConnection,
                  "https": http.client.HTTPSConnection}[endpoint.scheme]
        self.connection = client(endpoint.hostname, endpoint.port, timeout=timeout)
        self.path = endpoint.path or "/"
        if endpoint.query:
            self.path += "?" + endpoint.query
        self.headers = headers

    def _post(self, request):
        body = json.dumps(request, separators=(",", ":")).encode()
        headers = {"Content-Type": "application/json"}
        if self.headers:
            # A callback can sign the exact bytes sent, or refresh a token.
            headers.update(self.headers(body) if callable(self.headers) else self.headers)
        self.connection.request("POST", self.path, body, headers)
        with self.connection.getresponse() as response:
            data = response.read()
            if not 200 <= response.status < 300:
                raise RuntimeError(f"cache HTTP {response.status} {response.reason}")
        return json.loads(data)

    def get_many(self, version, hashes):
        return self._post(dict(op="get", version=version, hashes=hashes))

    def put_many(self, version, features):
        self._post(dict(op="put", version=version, features=features))

    def close(self):
        self.connection.close()


if __name__ == "__main__":
    token = os.environ.get("IMAGE_CACHE_TOKEN")
    cache = HttpCache(os.environ["IMAGE_CACHE_URL"],
                      {"Authorization": f"Bearer {token}"} if token else None)
    try:
        serve(cache)
    finally:
        cache.close()

"""Exercise GCS media requests against a disposable HTTP bucket."""

import gzip
import json
import threading
from http.server import BaseHTTPRequestHandler
from socketserver import TCPServer
from typing import ClassVar
from urllib.parse import parse_qs, unquote, urlsplit
from urllib.request import Request, urlopen

from run import server


class Bucket(BaseHTTPRequestHandler):
    objects: ClassVar[dict[str, bytes]] = {}

    def do_POST(self):
        url = urlsplit(self.path)
        if url.path != "/upload/storage/v1/b/test/o":
            return self.send_error(404)
        params = parse_qs(url.query)
        name = params["name"][0]
        if params.get("uploadType") != ["media"] or "Content-Length" not in self.headers:
            return self.send_error(400)
        if name in self.objects and params.get("ifGenerationMatch") == ["0"]:
            return self.send_error(412)
        self.objects[name] = self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.end_headers()

    def do_GET(self):
        url = urlsplit(self.path)
        name = unquote(url.path.removeprefix("/storage/v1/b/test/o/"))
        if name not in self.objects or url.query != "alt=media":
            return self.send_error(404)
        self.send_response(200)
        self.end_headers()
        self.wfile.write(self.objects[name])


with TCPServer(("127.0.0.1", 0), Bucket) as bucket:
    threading.Thread(target=bucket.serve_forever, daemon=True).start()
    with server(storage_endpoint=f"http://127.0.0.1:{bucket.server_address[1]}") as (env, _):
        base = env["BIGQUERY_ENDPOINT"] + "/bigquery/v2/projects/e2e/"

        def post(path, body):
            req = Request(base + path, json.dumps(body).encode(), {"Content-Type": "application/json"})
            with urlopen(req, timeout=10) as response:
                return json.load(response)

        post("datasets", {"datasetReference": {"datasetId": "d"}})
        sql = """EXPORT DATA OPTIONS(uri="gs://test/a,b/x + *.json.gz",format="JSON",compression="GZIP")
                 AS SELECT 9007199254740993 AS id"""
        query = {"configuration": {"query": {"query": sql, "useLegacySql": False}}}
        assert "errorResult" not in post("jobs", query)["status"]
        key = "a,b/x + 000000000000.json.gz"
        assert json.loads(gzip.decompress(Bucket.objects[key])) == {"id": "9007199254740993"}
        assert "errorResult" in post("jobs", query)["status"]
        load = {
            "destinationTable": {"projectId": "e2e", "datasetId": "d", "tableId": "restored"},
            "schema": {"fields": [{"name": "id", "type": "INTEGER"}]},
            "sourceFormat": "NEWLINE_DELIMITED_JSON",
            "sourceUris": ["gs://test/" + key],
        }
        assert "errorResult" not in post("jobs", {"configuration": {"load": load}})["status"]
        load.update(sourceUris=["gs://test/missing"], writeDisposition="WRITE_TRUNCATE")
        assert "errorResult" in post("jobs", {"configuration": {"load": load}})["status"]
        result = post("queries", {"query": "SELECT id FROM `e2e.d.restored`", "useLegacySql": False})
        assert result["rows"] == [{"f": [{"v": "9007199254740993"}]}]
        Bucket.objects["external.csv"] = b"id\n1\n"
        post("datasets/d/tables", {
            "tableReference": {"tableId": "external"},
            "schema": {"fields": [{"name": "id", "type": "INTEGER"}]},
            "externalDataConfiguration": {"sourceFormat": "CSV", "sourceUris": ["gs://test/external.csv"], "csvOptions": {"skipLeadingRows": 1}},
        })
        for value in (1, 2):
            Bucket.objects["external.csv"] = f"id\n{value}\n".encode()
            result = post("queries", {"query": "SELECT external.id FROM `e2e.d.external`"})
            assert result["rows"] == [{"f": [{"v": str(value)}]}]
            assert result["schema"]["fields"][0]["type"] == "INTEGER"
    bucket.shutdown()
print("GCS upload, download and recovery passed")

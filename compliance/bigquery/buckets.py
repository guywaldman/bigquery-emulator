"""A disposable loopback object store for the upstream SDK tests."""

from contextlib import contextmanager
import base64
import hashlib
from email import policy
from email.parser import BytesParser
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import threading
import uuid
import google_crc32c
from urllib.parse import parse_qs, unquote, urlsplit


@contextmanager
def serve(root):
    root = Path(root).resolve()

    class Handler(BaseHTTPRequestHandler):
        sessions = {}
        bucket_metadata = {}

        def log_message(self, *_args):
            pass

        def handle_one_request(self):
            try:
                super().handle_one_request()
            except (ValueError, KeyError, IndexError, json.JSONDecodeError):
                self.respond(
                    400, {"error": {"code": 400, "message": "Invalid request"}}
                )

        def respond(self, status, body=None, content_type="application/json"):
            if status >= 400 and body is None:
                body = {"error": {"code": status, "message": "Request failed"}}
            data = (
                b""
                if body is None
                else (json.dumps(body).encode() if isinstance(body, dict) else body)
            )
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def path_for(self, bucket, name=""):
            directory = (root / bucket).resolve()
            path = (directory / name).resolve()
            if (
                directory == root
                or not directory.is_relative_to(root)
                or not path.is_relative_to(directory)
                or "/" in bucket
                or bucket in ("", ".", "..")
            ):
                raise ValueError("invalid object path")
            return path

        def object_metadata(self, bucket, name, path):
            data = path.read_bytes()
            return {
                "kind": "storage#object",
                "bucket": bucket,
                "name": name,
                "size": str(len(data)),
                "generation": str(path.stat().st_mtime_ns),
                "crc32c": base64.b64encode(
                    google_crc32c.Checksum(data).digest()
                ).decode(),
                "md5Hash": base64.b64encode(hashlib.md5(data).digest()).decode(),
            }

        def do_POST(self):
            url = urlsplit(self.path)
            params = parse_qs(url.query)
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 <= length <= 64 * 1024 * 1024:
                return self.respond(413)
            data = self.rfile.read(length)
            if url.path == "/storage/v1/b":
                resource = json.loads(data)
                name = resource["name"]
                path = self.path_for(name)
                try:
                    path.mkdir()
                except FileExistsError:
                    return self.respond(
                        409, {"error": {"code": 409, "message": "Bucket exists"}}
                    )
                metadata = {
                    "kind": "storage#bucket",
                    "id": name,
                    "name": name,
                    "location": resource.get("location", "US"),
                }
                self.bucket_metadata[name] = metadata
                return self.respond(200, metadata)
            parts = url.path.strip("/").split("/")
            if (
                len(parts) != 6
                or parts[:4] != ["upload", "storage", "v1", "b"]
                or parts[5] != "o"
            ):
                return self.respond(404)
            bucket = unquote(parts[4])
            if not self.path_for(bucket).is_dir():
                return self.respond(404)
            upload = params.get("uploadType", [""])[0]
            if upload == "resumable":
                name = json.loads(data)["name"]
                session = uuid.uuid4().hex
                self.sessions[session] = (bucket, name)
                self.send_response(200)
                self.send_header(
                    "Location",
                    f"http://127.0.0.1:{self.server.server_port}/upload/session/{session}",
                )
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            if upload == "multipart":
                message = BytesParser(policy=policy.default).parsebytes(
                    (
                        "Content-Type: "
                        + self.headers["Content-Type"]
                        + "\r\nMIME-Version: 1.0\r\n\r\n"
                    ).encode()
                    + data
                )
                pieces = list(message.iter_parts())
                metadata = json.loads(pieces[0].get_payload(decode=True))
                name = metadata["name"]
                data = pieces[1].get_payload(decode=True)
            elif upload == "media":
                name = params.get("name", [""])[0]
            else:
                return self.respond(400)
            path = self.path_for(bucket, name)
            if params.get("ifGenerationMatch") == ["0"] and path.exists():
                return self.respond(412)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            return self.respond(200, self.object_metadata(bucket, name, path))

        def do_PUT(self):
            session = urlsplit(self.path).path.removeprefix("/upload/session/")
            if session not in self.sessions:
                return self.respond(404)
            length = int(self.headers.get("Content-Length", "0"))
            if not 0 <= length <= 64 * 1024 * 1024:
                return self.respond(413)
            if self.headers.get("Content-Range") != f"bytes 0-{length - 1}/{length}":
                return self.respond(400)
            bucket, name = self.sessions.pop(session)
            data = self.rfile.read(length)
            path = self.path_for(bucket, name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            return self.respond(200, self.object_metadata(bucket, name, path))

        def do_GET(self):
            url = urlsplit(self.path)
            parts = url.path.strip("/").split("/")
            if parts[:1] == ["download"]:
                parts = parts[1:]
            if len(parts) == 4 and parts[:3] == ["storage", "v1", "b"]:
                bucket = unquote(parts[3])
                if not self.path_for(bucket).is_dir():
                    return self.respond(404)
                return self.respond(
                    200,
                    self.bucket_metadata.get(
                        bucket, {"kind": "storage#bucket", "id": bucket, "name": bucket}
                    ),
                )
            if (
                len(parts) == 5
                and parts[:3] == ["storage", "v1", "b"]
                and parts[4] == "o"
            ):
                bucket = unquote(parts[3])
                directory = self.path_for(bucket)
                if not directory.is_dir():
                    return self.respond(404)
                items = [
                    self.object_metadata(bucket, str(path.relative_to(directory)), path)
                    for path in directory.rglob("*")
                    if path.is_file()
                ]
                return self.respond(200, {"kind": "storage#objects", "items": items})
            if len(parts) < 6 or parts[:3] != ["storage", "v1", "b"] or parts[4] != "o":
                return self.respond(404)
            bucket, name = unquote(parts[3]), unquote("/".join(parts[5:]))
            path = self.path_for(bucket, name)
            if not path.is_file():
                return self.respond(404)
            if parse_qs(url.query).get("alt") == ["media"]:
                return self.respond(200, path.read_bytes(), "application/octet-stream")
            return self.respond(200, self.object_metadata(bucket, name, path))

        def do_DELETE(self):
            parts = urlsplit(self.path).path.strip("/").split("/")
            if len(parts) < 4 or parts[:3] != ["storage", "v1", "b"]:
                return self.respond(404)
            bucket = unquote(parts[3])
            try:
                if len(parts) == 4:
                    self.path_for(bucket).rmdir()
                    self.bucket_metadata.pop(bucket, None)
                elif len(parts) >= 6 and parts[4] == "o":
                    path = self.path_for(bucket, unquote("/".join(parts[5:])))
                    path.unlink()
                    parent = path.parent
                    while parent != self.path_for(bucket):
                        try:
                            parent.rmdir()
                        except OSError:
                            break
                        parent = parent.parent
                else:
                    return self.respond(404)
            except FileNotFoundError:
                return self.respond(404)
            except OSError:
                return self.respond(409)
            return self.respond(204)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}"
    finally:
        server.shutdown()
        server.server_close()
        thread.join()

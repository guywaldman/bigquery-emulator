import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

import query_request


class QueryRequestTests(unittest.TestCase):
    def test_incomplete_job_is_polled_with_result_options(self):
        ref = {"jobId": "job/1", "location": "US"}
        result = {"jobComplete": True, "jobReference": ref, "schema": {"fields": []},
                  "rows": [{"f": []}], "pageToken": "next", "totalRows": "2"}
        with patch.object(query_request, "request", side_effect=[
            (200, {"jobComplete": False, "jobReference": ref}),
            (200, {"jobComplete": False}),
            (200, {key: value for key, value in result.items() if key != "jobReference"}),
        ]) as request, patch.object(query_request.time, "sleep"):
            status, response = query_request.query("http://server/projects/p/queries", {"query": "SELECT 1", "maxResults": 1})
        self.assertEqual((status, response), (200, result))
        url = request.call_args_list[1].args[0]
        self.assertEqual(urlsplit(url).path, "/projects/p/queries/job%2F1")
        self.assertEqual(parse_qs(urlsplit(url).query)["maxResults"], ["1"])
        self.assertEqual(parse_qs(urlsplit(url).query)["location"], ["US"])

    def test_poll_error_is_preserved(self):
        error = {"jobComplete": True, "errors": [{"reason": "invalidQuery"}]}
        with patch.object(query_request, "request", side_effect=[
            (200, {"jobComplete": False, "jobReference": {"jobId": "j"}}), (200, error),
        ]), patch.object(query_request.time, "sleep"):
            self.assertEqual(query_request.query("http://server/queries", {}), (200, {**error, "jobReference": {"jobId": "j"}}))

    def test_pagination_preserves_location_and_detects_incomplete_pages(self):
        from io import BytesIO
        from expected_values import Unsupported
        response = {"jobReference": {"jobId": "j", "location": "EU"}, "rows": [{"v": 1}], "totalRows": "2", "pageToken": "next"}
        with patch.object(query_request.urllib.request, "urlopen", return_value=BytesIO(b'{"jobComplete":true,"rows":[{"v":2}]}')) as request:
            result = query_request.fetch_pages("http://server/queries", response)
        self.assertEqual(result["rows"], [{"v": 1}, {"v": 2}])
        self.assertEqual(parse_qs(urlsplit(request.call_args.args[0]).query)["location"], ["EU"])
        with patch.object(query_request.urllib.request, "urlopen", return_value=BytesIO(b'{"jobComplete":false}')):
            with self.assertRaises(Unsupported):
                query_request.fetch_pages("http://server/queries", response)

    def test_truncated_http_response_is_transport_error(self):
        with patch.object(query_request.urllib.request, "urlopen", side_effect=query_request.http.client.IncompleteRead(b"partial")):
            status, response = query_request.request("http://server/queries", {})
        self.assertEqual(status, 0)
        self.assertIn("transport", response)

    def test_job_errors_distinguish_warnings_from_failure(self):
        response = {"errors": [{"message": "diagnostic"}], "jobReference": {"jobId": "j", "location": "US"}}
        with patch.object(query_request, "request", return_value=(200, {"status": {"state": "DONE"}})):
            self.assertFalse(query_request.query_failed("http://server/queries", 200, response))
        with patch.object(query_request, "request", return_value=(200, {"status": {"state": "DONE", "errorResult": {"reason": "invalidQuery"}}})):
            self.assertTrue(query_request.query_failed("http://server/queries", 200, response))
        with patch.object(query_request, "request", return_value=(0, {})):
            self.assertIsNone(query_request.query_failed("http://server/queries", 200, response))

    def test_incomplete_without_reference_and_deadline_fail(self):
        with patch.object(query_request, "request", return_value=(200, {"jobComplete": False})):
            self.assertEqual(query_request.query("http://server/queries", {})[0], 0)
        with patch.object(query_request, "request", return_value=(200, {"jobComplete": False, "jobReference": {"jobId": "j"}})), \
             patch.object(query_request.time, "monotonic", side_effect=[0, 31]):
            self.assertEqual(query_request.query("http://server/queries", {}), (0, {"transport": "query completion timed out"}))


@unittest.skipUnless(__import__("os").environ.get("GOOGLESQL_TEST_SERVER"), "set GOOGLESQL_TEST_SERVER to a built server")
class QueryRequestServerTests(unittest.TestCase):
    def test_delayed_fixture_result_and_error(self):
        import os
        import re
        import signal
        import subprocess
        import tempfile
        import time

        with tempfile.TemporaryDirectory() as directory:
            with open(os.path.join(directory, "server.log"), "w+") as log:
                server = subprocess.Popen([os.environ["GOOGLESQL_TEST_SERVER"], "--port", "0", "--grpc-port", "0", "--log-level", "info", "--export-dir", directory], stdout=log, stderr=log)
                try:
                    for _ in range(100):
                        log.seek(0)
                        match = re.search(r"REST (http\S+)", log.read())
                        if match:
                            break
                        if server.poll() is not None:
                            self.fail("server exited during startup")
                        time.sleep(0.1)
                    else:
                        self.fail("server startup timed out")
                    url = match[1] + "/bigquery/v2/projects/p/queries"
                    seen = []
                    original = query_request.request
                    def record(*args, **kwargs):
                        result = original(*args, **kwargs)
                        seen.append(result)
                        return result
                    with patch.object(query_request, "request", side_effect=record):
                        for sql in ("CREATE SCHEMA poll_test", "CREATE TABLE poll_test.t AS SELECT 42 AS x", "SELECT x FROM poll_test.t"):
                            status, result = query_request.query(url, {"query": sql, "useLegacySql": False, "timeoutMs": 0, "maxResults": 1})
                            self.assertEqual(status, 200, result)
                            self.assertTrue(result.get("jobComplete"))
                            self.assertFalse(result.get("errors"), result)
                        self.assertEqual(result["rows"][0]["f"][0]["v"], "42")
                        status, result = query_request.query(url, {"query": "SELECT x FROM UNNEST([1,2,3]) x ORDER BY x", "useLegacySql": False, "timeoutMs": 0, "maxResults": 1})
                        self.assertEqual(status, 200, result)
                        pages = query_request.fetch_pages(url, result)
                        self.assertEqual([row["f"][0]["v"] for row in pages["rows"]], ["1", "2", "3"])
                        status, result = query_request.query(url, {"query": "SELECT * FROM poll_test.no_such_table", "useLegacySql": False, "timeoutMs": 0})
                        self.assertEqual(status, 200, result)
                        self.assertTrue(result.get("errors"), result)
                        self.assertTrue(query_request.query_failed(url, status, result))
                    self.assertTrue(any(response.get("jobComplete") is False for _, response in seen), seen)
                finally:
                    server.send_signal(signal.SIGINT)
                    try:
                        server.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        server.kill()
                        server.wait()


if __name__ == "__main__":
    unittest.main()

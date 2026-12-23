import http.client
import json
import time
import urllib.error
import urllib.parse
import urllib.request

from expected_values import Unsupported


def request(url, body=None, timeout=4):
    try:
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(url, data, {"Content-Type": "application/json"})
        with urllib.request.urlopen(req, timeout=timeout) as response:
            return response.status, json.load(response)
    except urllib.error.HTTPError as error:
        try:
            return error.code, json.load(error)
        except (ValueError, OSError, http.client.HTTPException) as exc:
            return 0, {"transport": str(exc)}
    except (urllib.error.URLError, OSError, ValueError, http.client.HTTPException) as error:
        return 0, {"transport": str(error)}


def query(url, body, deadline_seconds=30):
    deadline = time.monotonic() + deadline_seconds
    status, response = request(url, body, timeout=min(4, deadline_seconds))
    ref = response.get("jobReference", {})
    while status == 200 and response.get("jobComplete") is False:
        ref = response.get("jobReference") or ref
        job_id = ref.get("jobId")
        if not job_id:
            return 0, {"transport": "incomplete query response without job ID"}
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return 0, {"transport": "query completion timed out"}
        params = {"timeoutMs": min(2000, max(1, int(remaining * 1000)))}
        if body.get("maxResults") is not None:
            params["maxResults"] = body["maxResults"]
        if ref.get("location"):
            params["location"] = ref["location"]
        poll_url = (
            url + "/" + urllib.parse.quote(job_id, safe="") + "?" + urllib.parse.urlencode(params)
        )
        time.sleep(min(0.1, remaining))
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return 0, {"transport": "query completion timed out"}
        status, response = request(poll_url, timeout=min(4, remaining))
    if status == 200 and ref and "jobReference" not in response:
        response = {**response, "jobReference": ref}
    return status, response


def query_failed(url, status, response):
    """Return None when an error-bearing response cannot be verified."""
    if status != 200:
        return True
    if not response.get("errors"):
        return False
    job_id = response.get("jobReference", {}).get("jobId")
    if not job_id:
        return None
    job_url = url.replace("/queries", "/jobs/") + urllib.parse.quote(job_id, safe="")
    location = response["jobReference"].get("location")
    if location:
        job_url += "?" + urllib.parse.urlencode({"location": location})
    job_status, job = request(job_url)
    if job_status != 200 or job.get("status", {}).get("state") != "DONE":
        return None
    return bool(job["status"].get("errorResult"))


def fetch_pages(url, response):
    total = int(response.get("totalRows", len(response.get("rows", []))))
    if total > 10000:
        raise Unsupported("result exceeds pagination bound")
    rows = list(response.get("rows", []))
    token = response.get("pageToken")
    seen = set()
    job_id = response.get("jobReference", {}).get("jobId")
    while token:
        if not job_id or token in seen:
            raise Unsupported("invalid pagination token")
        seen.add(token)
        params = {"pageToken": token, "maxResults": 100}
        if location := response.get("jobReference", {}).get("location"):
            params["location"] = location
        page_url = (
            url
            + "/"
            + urllib.parse.quote(job_id, safe="")
            + "?"
            + urllib.parse.urlencode(params)
        )
        try:
            with urllib.request.urlopen(page_url, timeout=4) as page:
                data = json.load(page)
        except (urllib.error.URLError, OSError, ValueError, http.client.HTTPException) as exc:
            raise Unsupported("pagination request failed") from exc
        if data.get("jobComplete") is False or query_failed(
            url,
            200,
            {**data, "jobReference": data.get("jobReference") or response.get("jobReference", {})},
        ) is not False:
            raise Unsupported("pagination response failed or was incomplete")
        rows.extend(data.get("rows", []))
        if len(rows) > total:
            raise Unsupported("pagination row count mismatch")
        token = data.get("pageToken")
    if len(rows) != total:
        raise Unsupported("incomplete response")
    return {**response, "rows": rows}

# /// script
# dependencies = ["grpcio", "requests"]
# ///
import os

import grpc
import requests

token = os.environ["BQ_EMULATOR_TOKEN"]
endpoint = os.environ["BIGQUERY_ENDPOINT"]
rest = endpoint + "/bigquery/v2/projects/e2e/datasets"
for path in ["/$discovery/rest?version=v2", "/discovery/v1/apis/bigquery/v2/rest"]:
    doc = requests.get(endpoint + path, headers={"Authorization": f"Bearer {token}"}, timeout=5).json()
    assert doc["baseUrl"] == endpoint + "/bigquery/v2/"
    assert doc["rootUrl"] == endpoint + "/"
    assert doc["resources"]["jobs"]["methods"]["query"]["httpMethod"] == "POST"
with grpc.insecure_channel(os.environ["BIGQUERY_STORAGE_ENDPOINT"]) as channel:
    read = channel.unary_unary("/google.cloud.bigquery.storage.v1.BigQueryRead/CreateReadSession")
    write = channel.unary_unary("/google.cloud.bigquery.storage.v1.BigQueryWrite/CreateWriteStream")
    for value in [None, "Basic test", "Bearer invalid", f"Bearer {token}"]:
        accepted = value == f"Bearer {token}"
        headers = {"authorization": value} if value else {}
        response = requests.get(rest, headers=headers, timeout=5)
        assert response.status_code == (200 if accepted else 401), response.text
        if not accepted:
            assert response.json()["error"]["code"] == 401
        for rpc in [read, write]:
            try:
                rpc(b"", metadata=tuple(headers.items()), timeout=5)
            except grpc.RpcError as error:
                if accepted:
                    assert error.code() == grpc.StatusCode.INVALID_ARGUMENT, error
                else:
                    assert error.code() == grpc.StatusCode.UNAUTHENTICATED, error
            else:
                raise AssertionError("empty request should fail validation")
print("REST and Storage authentication passed")

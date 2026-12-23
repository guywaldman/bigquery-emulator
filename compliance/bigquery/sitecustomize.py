"""Direct the upstream clients to the local emulator with anonymous credentials."""

import os

import google.auth
from google.auth.credentials import AnonymousCredentials

os.environ.pop("GOOGLE_APPLICATION_CREDENTIALS", None)
os.environ.pop("CLOUDSDK_AUTH_ACCESS_TOKEN", None)
google.auth.default = lambda *args, **kwargs: (
    AnonymousCredentials(),
    "local-test-project",
)

import requests
from urllib.parse import urlsplit, urlunsplit

original_request = requests.Session.request


def local_request(self, method, url, *args, **kwargs):
    parsed = urlsplit(url)
    if parsed.hostname == "bigquery.googleapis.com":
        endpoint = urlsplit(os.environ["BIGQUERY_ENDPOINT"])
        url = urlunsplit(
            (
                endpoint.scheme,
                endpoint.netloc,
                parsed.path,
                parsed.query,
                parsed.fragment,
            )
        )
    return original_request(self, method, url, *args, **kwargs)


requests.Session.request = local_request

if endpoint := os.environ.get("BIGQUERY_STORAGE_ENDPOINT"):
    import grpc
    from google.cloud import bigquery_storage_v1, bigquery_storage_v1beta2

    for client in (
        bigquery_storage_v1.BigQueryReadClient,
        bigquery_storage_v1.BigQueryWriteClient,
        bigquery_storage_v1beta2.BigQueryReadClient,
    ):
        original_init = client.__init__
        transport = client.get_transport_class("grpc")
        target = (
            os.environ.get("BIGQUERY_STORAGE_WRITE_ENDPOINT", endpoint)
            if client is bigquery_storage_v1.BigQueryWriteClient
            else endpoint
        )

        def local_init(
            self,
            *args,
            _original=original_init,
            _transport=transport,
            _target=target,
            **kwargs,
        ):
            if kwargs.get("transport") is None:
                kwargs.pop("credentials", None)
                kwargs["transport"] = _transport(channel=grpc.insecure_channel(_target))
            _original(self, *args, **kwargs)

        client.__init__ = local_init

if endpoint := os.environ.get("BQ_TAG_SERVICES_ENDPOINT"):
    import grpc
    from google.cloud.datacatalog_v1 import PolicyTagManagerClient
    from google.cloud.resourcemanager_v3 import TagKeysClient, TagValuesClient

    for client in (PolicyTagManagerClient, TagKeysClient, TagValuesClient):
        original_init = client.__init__
        transport = client.get_transport_class("grpc")

        def local_init(self, *args, _original=original_init, _transport=transport, **kwargs):
            if kwargs.get("transport") is None:
                kwargs.pop("credentials", None)
                kwargs["transport"] = _transport(channel=grpc.insecure_channel(endpoint))
            _original(self, *args, **kwargs)

        client.__init__ = local_init

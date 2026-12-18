"""Optional loopback gRPC proxy for exercising append-stream reconnects."""

from concurrent import futures
from contextlib import contextmanager
from queue import Queue
from threading import Thread

import grpc


@contextmanager
def append_fault_proxy(endpoint, abort_after):
    if abort_after < 1:
        raise ValueError("abort-after must be positive")
    channel = grpc.insecure_channel(endpoint)
    server = grpc.server(futures.ThreadPoolExecutor(max_workers=16))
    prefix = "/google.cloud.bigquery.storage.v1.BigQueryWrite/"

    def append(requests, context):
        responses = Queue(maxsize=2)
        abort = object()
        done = object()

        def forward():
            for index, request in enumerate(requests):
                if index == abort_after:
                    responses.put(abort)
                    return
                yield request

        call = channel.stream_stream(prefix + "AppendRows")(forward())

        def receive():
            try:
                for response in call:
                    responses.put(response)
            except grpc.RpcError as error:
                responses.put(error)
            finally:
                responses.put(done)

        Thread(target=receive, daemon=True).start()
        try:
            while True:
                response = responses.get()
                if response is abort:
                    context.abort(
                        grpc.StatusCode.ABORTED,
                        f"Closing the stream on request intervals: {abort_after}",
                    )
                if response is done:
                    return
                if isinstance(response, grpc.RpcError):
                    context.abort(response.code(), response.details())
                yield response
        finally:
            call.cancel()

    def unary(method):
        call = channel.unary_unary(prefix + method)

        def forward(request, context):
            try:
                return call(request)
            except grpc.RpcError as error:
                context.abort(error.code(), error.details())

        return forward

    handlers = {"AppendRows": grpc.stream_stream_rpc_method_handler(append)}
    for method in (
        "CreateWriteStream",
        "GetWriteStream",
        "FinalizeWriteStream",
        "BatchCommitWriteStreams",
        "FlushRows",
    ):
        handlers[method] = grpc.unary_unary_rpc_method_handler(unary(method))
    server.add_generic_rpc_handlers(
        (grpc.method_handlers_generic_handler(prefix.strip("/"), handlers),)
    )
    port = server.add_insecure_port("127.0.0.1:0")
    if not port:
        raise RuntimeError("Unable to bind fault proxy")
    server.start()
    try:
        yield f"127.0.0.1:{port}"
    finally:
        server.stop(0).wait()
        channel.close()


if __name__ == "__main__":
    import sys

    with append_fault_proxy(sys.argv[1], int(sys.argv[2])) as address:
        print(address, flush=True)
        sys.stdin.read()

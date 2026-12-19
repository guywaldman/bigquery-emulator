"""Small stateful tag services for offline client integration tests."""

from concurrent import futures
from contextlib import contextmanager
from threading import Lock
from uuid import uuid4

import grpc
from google.cloud import datacatalog_v1, resourcemanager_v3
from google.longrunning import operations_pb2
from google.protobuf import empty_pb2


@contextmanager
def serve():
    lock = Lock()
    resources = {}

    def create(kind, field, prefix, operation=False):
        def handler(request, context):
            obj = getattr(request, field)
            parent = getattr(request, 'parent', '') or obj.parent
            with lock:
                if kind in ('tagValues', 'policyTags') and parent not in resources:
                    context.abort(grpc.StatusCode.NOT_FOUND, 'Parent not found')
                if kind == 'policyTags' and obj.parent_policy_tag:
                    if obj.parent_policy_tag not in resources or not obj.parent_policy_tag.startswith(parent + '/policyTags/'):
                        context.abort(grpc.StatusCode.NOT_FOUND, 'Parent policy tag not found')
                obj.name = f'{prefix(parent)}/{uuid4().hex}'
                resources[obj.name] = obj
            if operation:
                result = operations_pb2.Operation(name=f'operations/{uuid4().hex}', done=True)
                result.response.Pack(type(obj).pb(obj))
                return result
            return obj
        return handler

    def delete(operation=False):
        def handler(request, context):
            with lock:
                if request.name not in resources:
                    context.abort(grpc.StatusCode.NOT_FOUND, 'Resource not found')
                if request.name.startswith('tagKeys/') and any(
                    getattr(v, 'parent', None) == request.name for v in resources.values()
                ):
                    context.abort(grpc.StatusCode.FAILED_PRECONDITION, 'Resource has children')
                obj = resources.pop(request.name)
                for name in list(resources):
                    if name.startswith(request.name + '/'):
                        resources.pop(name)
            if operation:
                result = operations_pb2.Operation(name=f'operations/{uuid4().hex}', done=True)
                result.response.Pack(type(obj).pb(obj))
                return result
            return empty_pb2.Empty()
        return handler

    def rpc(request_type, handler, response_type):
        return grpc.unary_unary_rpc_method_handler(
            handler, request_deserializer=request_type.deserialize,
            response_serializer=response_type.SerializeToString
            if response_type in (operations_pb2.Operation, empty_pb2.Empty)
            else response_type.serialize,
        )

    rm = resourcemanager_v3.types
    dc = datacatalog_v1.types
    server = grpc.server(futures.ThreadPoolExecutor(max_workers=8))
    server.add_generic_rpc_handlers((
        grpc.method_handlers_generic_handler('google.cloud.resourcemanager.v3.TagKeys', {
            'CreateTagKey': rpc(rm.CreateTagKeyRequest, create('tagKeys', 'tag_key', lambda _: 'tagKeys', True), operations_pb2.Operation),
            'DeleteTagKey': rpc(rm.DeleteTagKeyRequest, delete(True), operations_pb2.Operation),
        }),
        grpc.method_handlers_generic_handler('google.cloud.resourcemanager.v3.TagValues', {
            'CreateTagValue': rpc(rm.CreateTagValueRequest, create('tagValues', 'tag_value', lambda _: 'tagValues', True), operations_pb2.Operation),
            'DeleteTagValue': rpc(rm.DeleteTagValueRequest, delete(True), operations_pb2.Operation),
        }),
        grpc.method_handlers_generic_handler('google.cloud.datacatalog.v1.PolicyTagManager', {
            'CreateTaxonomy': rpc(dc.CreateTaxonomyRequest, create('taxonomies', 'taxonomy', lambda p: p + '/taxonomies'), dc.Taxonomy),
            'CreatePolicyTag': rpc(dc.CreatePolicyTagRequest, create('policyTags', 'policy_tag', lambda p: p + '/policyTags'), dc.PolicyTag),
            'DeleteTaxonomy': rpc(dc.DeleteTaxonomyRequest, delete(), empty_pb2.Empty),
        }),
    ))
    port = server.add_insecure_port('127.0.0.1:0')
    server.start()
    try:
        yield f'127.0.0.1:{port}'
    finally:
        server.stop(0).wait()


if __name__ == "__main__":
    import sys

    with serve() as address:
        print(address, flush=True)
        sys.stdin.read()

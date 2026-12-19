import grpc
import pytest
from google.api_core.exceptions import FailedPrecondition, NotFound
from google.cloud import datacatalog_v1 as dc, resourcemanager_v3 as rm

from tag_services import serve


def client(cls, endpoint):
    transport = cls.get_transport_class('grpc')(channel=grpc.insecure_channel(endpoint))
    return cls(transport=transport)


def test_resource_tag_lifecycle():
    with serve() as endpoint:
        keys = client(rm.TagKeysClient, endpoint)
        values = client(rm.TagValuesClient, endpoint)
        key = keys.create_tag_key(tag_key=rm.TagKey(parent='projects/p', short_name='env')).result()
        value = values.create_tag_value(tag_value=rm.TagValue(parent=key.name, short_name='dev')).result()
        with pytest.raises(FailedPrecondition):
            keys.delete_tag_key(name=key.name).result()
        values.delete_tag_value(name=value.name).result()
        keys.delete_tag_key(name=key.name).result()
        with pytest.raises(NotFound):
            keys.delete_tag_key(name=key.name).result()


def test_taxonomy_lifecycle():
    with serve() as endpoint:
        catalog = client(dc.PolicyTagManagerClient, endpoint)
        taxonomy = catalog.create_taxonomy(parent='projects/p/locations/us', taxonomy=dc.Taxonomy(display_name='test'))
        tag = catalog.create_policy_tag(parent=taxonomy.name, policy_tag=dc.PolicyTag(display_name='private'))
        assert tag.name.startswith(taxonomy.name + '/policyTags/')
        child = catalog.create_policy_tag(parent=taxonomy.name, policy_tag=dc.PolicyTag(display_name='child', parent_policy_tag=tag.name))
        assert child.parent_policy_tag == tag.name
        with pytest.raises(NotFound):
            catalog.create_policy_tag(parent=taxonomy.name, policy_tag=dc.PolicyTag(display_name='orphan', parent_policy_tag=tag.name + '-missing'))
        catalog.delete_taxonomy(name=taxonomy.name)
        with pytest.raises(NotFound):
            catalog.delete_taxonomy(name=taxonomy.name)

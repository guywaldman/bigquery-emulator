import pathlib
import tempfile
import unittest

from proto_fixture import eligible_query, fixture_reference, map_fixture


class ProtoFixtureTest(unittest.TestCase):
    def test_fixture_references_ignore_strings_and_comments(self):
        self.assertIsNone(fixture_reference("SELECT 'Test2' -- Test2\n FROM Other", 'Test2'))
        self.assertTrue(fixture_reference('SELECT id FROM `Test2`', 'Test2'))
        self.assertTrue(fixture_reference('SELECT id FROM p.Test2', 'Test2'))
        self.assertFalse(fixture_reference('SELECT x FROM a, Test2', 'Test2'))

    def test_mapping_and_guards(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            (root / 'schema.proto').write_text('package p; message M { optional int32 n = 1; repeated string s = 2; }')
            contents = '[load_proto_files=schema.proto]\n[load_proto_names=p.M]'
            sql = "CREATE TABLE t AS SELECT (SELECT AS `p.M` 1 n, ['a', 'b'] s) info"
            mapped, fields = map_fixture(sql, contents, root)
            self.assertIn('SELECT AS STRUCT', mapped)
            self.assertTrue(eligible_query('SELECT info.s FROM t', 'ARRAY<STRUCT<STRING>>[]', fields))
            self.assertTrue(eligible_query('SELECT 1 FROM t', 'ARRAY<STRUCT<INT64>>[]', fields))
            self.assertFalse(eligible_query('SELECT info FROM t', 'ARRAY<STRUCT<STRING>>[]', fields))
            self.assertFalse(eligible_query('SELECT info.n FROM t', 'ARRAY<STRUCT<INT64>>[]', fields))
            self.assertFalse(eligible_query('SELECT TO_JSON(x) FROM t x', 'ARRAY<STRUCT<STRING>>[]', fields, 't'))
            self.assertFalse(eligible_query('SELECT x FROM t x', 'ARRAY<STRUCT<STRING>>[]', fields, 't'))
            self.assertFalse(eligible_query('SELECT info.missing FROM t', 'ARRAY<STRUCT<INT64>>[]', fields))
            self.assertFalse(eligible_query('SELECT * FROM t', 'ARRAY<STRUCT<INT64>>[]', fields))
            self.assertFalse(eligible_query('SELECT 1 FROM t', 'ARRAY<STRUCT<PROTO<p.M>>>[]', fields))
            self.assertIsNone(map_fixture(sql.replace('1 n', '1 missing'), contents, root))
            self.assertIsNone(map_fixture(sql.replace('1 n', '2147483648 n'), contents, root))
            self.assertIsNone(map_fixture(sql.replace("['a', 'b']", "['a', NULL]"), contents, root))
            self.assertIsNone(map_fixture(sql, contents.replace('p.M]', 'p.Other]'), root))
            (root / 'escape.proto').symlink_to('/etc/passwd')
            self.assertIsNone(map_fixture(sql, contents.replace('schema.proto', 'escape.proto'), root))
            self.assertIsNone(map_fixture(sql, contents.replace('schema.proto', '/etc/passwd.proto'), root))

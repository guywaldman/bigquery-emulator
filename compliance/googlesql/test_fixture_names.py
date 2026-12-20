import unittest

from fixture_names import depends_on_failed_fixture, fixture_name


class FixtureNamesTest(unittest.TestCase):
    def test_property_graph(self):
        self.assertEqual(fixture_name("CREATE PROPERTY GRAPH aml NODE TABLES (account)"), "aml")
        self.assertEqual(fixture_name("CREATE OR REPLACE PROPERTY GRAPH `p.d.g` NODE TABLES (t)"), "g")

    def test_existing_and_unnamed(self):
        self.assertEqual(fixture_name("CREATE TABLE FUNCTION f() AS (SELECT 1)"), "f")
        self.assertIsNone(fixture_name("INSERT INTO t VALUES (1)"))

    def test_graph_dependency_is_attributed_by_name(self):
        fixtures = [{"name": fixture_name("CREATE PROPERTY GRAPH aml NODE TABLES (t)"), "status": 400}]
        self.assertTrue(depends_on_failed_fixture("GRAPH aml MATCH (n) RETURN n", fixtures))
        self.assertFalse(depends_on_failed_fixture("SELECT * FROM unrelated", fixtures))
        self.assertFalse(depends_on_failed_fixture("GRAPH aml2 MATCH (n) RETURN n", fixtures))


if __name__ == "__main__":
    unittest.main()

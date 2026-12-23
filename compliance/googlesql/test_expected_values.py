import unittest
import math

from expected_values import (
    Unsupported,
    compare_response,
    dml_state_projection,
    dml_affected_rows_match,
    compare_null_array_response,
    explicit_aliases,
    parse_dml_expected,
    parse_expected,
    parse_null_array_expected,
    parameter_from_field,
    schema_matches,
    select_array_projection,
    null_array_probe_is_stable,
    map_type_mapped,
    verified_error,
    parse_type,
    uuid_string_mapping,
    probed_type_matches,
    compare_nested_response,
    visible_null_arrays,
    string_array_literal_parameter,
)


def response(fields, rows):
    return {
        "jobComplete": True,
        "schema": {"fields": fields},
        "totalRows": str(len(rows)),
        "rows": rows,
    }


class ExpectedValuesTest(unittest.TestCase):
    def test_float32_array_parameter_requires_adapter_capability(self):
        field = {"name": "arr_param", "type": "FLOAT", "mode": "REPEATED"}
        cell = {"v": [{"v": "7"}, {"v": "8"}]}
        directive = "ARRAY<FLOAT>[7.0, 8.0] AS arr_param"
        fallback = parameter_from_field(field, cell, directive)
        self.assertEqual(fallback["parameterType"]["arrayType"]["type"], "FLOAT64")
        param = parameter_from_field(field, cell, directive, float32_literals=True)
        self.assertEqual(param["parameterType"], {"type": "ARRAY", "arrayType": {"type": "FLOAT32"}})
        ordinary = parameter_from_field(field, cell, "ARRAY<FLOAT64>[7,8] AS arr_param", float32_literals=True)
        self.assertEqual(ordinary["parameterType"]["arrayType"]["type"], "FLOAT64")
    def test_function_errors_require_matching_reason_and_function(self):
        def error(message, reason="invalidQuery"):
            return {"error": {"message": message, "errors": [{"reason": reason}]}}
        cases = [
            ("LAG", "The offset to the function LAG must not be negative"),
            ("LEAD", "The offset to the function LEAD must not be null"),
            ("NTH_VALUE", "The N value for the NthValue function must be positive"),
            ("NTILE", "The N value (number of buckets) for the NTILE function must not be NULL"),
            ("APPROX_TOP_COUNT", "The second argument to APPROX_TOP_COUNT function must be positive"),
            ("APPROX_TOP_SUM", "The second argument to APPROX_TOP_SUM function cannot be greater than 100000"),
        ]
        for function, message in cases:
            expected = "ERROR: generic::out_of_range: " + message
            sql = f"SELECT {function}(x, @n) FROM t"
            self.assertTrue(verified_error(expected, 400, error(message), sql))
            self.assertFalse(verified_error(expected, 500, error(message), sql))
            self.assertFalse(verified_error(expected, 400, error(message, "other"), sql))
            self.assertFalse(verified_error(expected, 400, error("Invalid query"), sql))
            self.assertFalse(verified_error(expected + " extra", 400, error(message), sql))
            self.assertFalse(verified_error(expected, 400, error(message), f"SELECT '{function}('"))
            self.assertFalse(verified_error(expected, 400, error(message), f"SELECT 1 /* {function}( */"))
            self.assertFalse(verified_error(expected, 400, error(message), sql + " WHERE ERROR('x')"))

    def test_interval_range_error_requires_exact_field_and_value(self):
        expected = "ERROR: generic::out_of_range: Interval field months '120001' is out of range -120000 to 120000"
        def error(message, reason="invalidQuery"):
            return {"error": {"message": message, "errors": [{"reason": reason}]}}
        message = "Interval field months '120001' is out of range -120000 to 120000"
        self.assertTrue(verified_error(expected, 400, error(message)))
        self.assertFalse(verified_error(expected, 500, error(message)))
        self.assertFalse(verified_error(expected, 400, error(message, "other")))
        self.assertFalse(verified_error(expected, 400, error(message.replace("120001", "120002"))))
        self.assertFalse(verified_error(expected, 400, error("Invalid query")))
        self.assertFalse(verified_error(expected.replace("120001", "120000"), 400, error(message.replace("120001", "120000"))))
        self.assertFalse(verified_error(expected.replace("months", "days"), 400, error(message.replace("months", "days"))))

    def test_align_error_requires_exact_reason_and_align_operator(self):
        def actual(message, reason="invalidQuery"):
            return {"error": {"message": message, "errors": [{"reason": reason}]}}

        messages = [
            "Timestamp values must be unique within a partition",
            "Timestamp value in a time-series cannot be NULL",
            "ALIGN PERIOD evaluated to NULL",
            "ALIGN PERIOD must be positive",
            "ALIGN PERIOD multiplier must be positive",
        ]
        for message in messages:
            expected = "ERROR: generic::out_of_range: " + message
            sql = "SELECT * FROM data ALIGN (TIMESTAMP ts PERIOD INTERVAL 1 MINUTE)"
            self.assertTrue(verified_error(expected, 400, actual(message), sql))
            self.assertFalse(verified_error(expected, 500, actual(message), sql))
            self.assertFalse(verified_error(expected, 400, actual("Invalid query"), sql))
            self.assertFalse(verified_error(expected, 400, actual(message, "other"), sql))
            self.assertFalse(verified_error(expected, 400, actual(message), "SELECT 'ALIGN ('"))
            self.assertFalse(verified_error(expected, 400, actual(message), "SELECT * FROM data /* ALIGN ( */"))
            self.assertFalse(verified_error(expected, 400, actual(message), sql + " WHERE ERROR('x')"))
        self.assertFalse(verified_error("ERROR: generic::out_of_range: " + messages[0], 400, actual(messages[1]), sql))

    def test_map_error_requires_exact_reason_and_unambiguous_literal_key(self):
        def actual(message):
            return {"error": {"message": message, "errors": [{"reason": "invalidQuery"}]}}

        cases = [
            ("Duplicate map key", "Duplicate map keys are not allowed, but got multiple instances of key: NULL", "SELECT MAP_FROM_ARRAY([(NULL, 1), (CAST(NULL AS STRING), 2)])"),
            ("Map key not found", 'Key not found in map: "b"', "SELECT MAP_FROM_ARRAY([('a', 1)])[KEY('b')]"),
            ("Map key already exists", 'Key already exists in map: "a"', "SELECT MAP_INSERT(MAP_FROM_ARRAY([('a', 1)]), 'a', 3)"),
            ("Map key does not exist", 'Key does not exist in map: "c"', "SELECT MAP_REPLACE(MAP_FROM_ARRAY([('a', 1)]), 'c', 3)"),
            ("Duplicate map key argument", "Key provided more than once as argument: nan", "SELECT MAP_INSERT(MAP_FROM_ARRAY([(0.0, 1)]), CAST('nan' AS DOUBLE), 2, CAST('nan' AS DOUBLE), 3)"),
        ]
        for message, reason, sql in cases:
            expected = "ERROR: generic::out_of_range: " + reason
            self.assertTrue(verified_error(expected, 400, actual(message), sql), sql)
            self.assertFalse(verified_error(expected, 400, actual("Invalid query"), sql))
            self.assertFalse(verified_error(expected, 400, actual(message), sql + " FROM t"))
            self.assertFalse(verified_error(expected, 500, actual(message), sql))
        expected = 'ERROR: generic::out_of_range: Key provided more than once as argument: "a"'
        sql = "SELECT MAP_INSERT(MAP_FROM_ARRAY([('z', 1)]), 'a', 1, 'a', 2, 'b', 3, 'b', 4)"
        self.assertFalse(verified_error(expected, 400, actual("Duplicate map key argument"), sql))
        self.assertFalse(verified_error(expected.replace('"a"', '"b"'), 400, actual("Duplicate map key argument"), "SELECT MAP_INSERT(MAP_FROM_ARRAY([('z',1)]), 'a',1,'a',2)"))
        self.assertFalse(verified_error(expected, 400, actual("Duplicate map key argument"), "SELECT IF(FALSE, MAP_INSERT(MAP_FROM_ARRAY([('z',1)]), 'a',1,'a',2), ERROR('Duplicate map key argument'))"))
        self.assertFalse(verified_error(expected, 400, actual("Duplicate map key argument"), "SELECT MAP_INSERT(MAP_FROM_ARRAY([('z',1)]), 'a', ERROR('Duplicate map key argument'), 'a',2)"))
        self.assertFalse(verified_error(expected, 400, actual("Duplicate map key argument"), "SELECT MAP_INSERT(MAP_FROM_ARRAY([('z',1)]), 'a', MAP_INSERT(MAP_FROM_ARRAY([('x',0)]), 'b',1,'b',2), 'a',2)"))
        source_error = 'ERROR: generic::out_of_range: Duplicate map keys are not allowed, but got multiple instances of key: "a"'
        self.assertFalse(verified_error(source_error, 400, actual("Duplicate map key"), "SELECT MAP_FROM_ARRAY([('a', MAP_FROM_ARRAY([('b',1),('b',2)])),('a',1)])"))

    def test_uuid_mapping_requires_matching_logical_type(self):
        parsed = parse_expected('ARRAY<STRUCT<ARRAY<>>>[{ARRAY<UUID>[00000000-0000-0000-0000-000000000001]}]')
        typ = parsed[0].children[0]
        values = tuple(row[0] for row in parsed[1].values)
        self.assertTrue(probed_type_matches(typ, values, parse_type('ARRAY<UUID>')))
        self.assertFalse(probed_type_matches(typ, values, parse_type('ARRAY<STRING>')))
        self.assertFalse(probed_type_matches(parse_type('STRUCT<a UUID>'), (), parse_type('STRUCT<b UUID>')))
        actual = response([{'name':'f0_', 'type':'STRING', 'mode':'REPEATED'}], [{'f':[{'v':[{'v':'00000000-0000-0000-0000-000000000001'}]}]}])
        self.assertTrue(compare_response(actual, uuid_string_mapping(*parsed)))
        actual['rows'][0]['f'][0]['v'][0]['v'] = '00000000-0000-0000-0000-000000000002'
        self.assertFalse(compare_response(actual, uuid_string_mapping(*parsed)))

    def test_nested_array_values_and_nulls_are_checked(self):
        parsed = parse_expected('ARRAY<STRUCT<ARRAY<>>>[{ARRAY<ARRAY<>>[ARRAY<INT64>[1,2],ARRAY<INT64>(NULL),ARRAY<INT64>[]]}]', allow_null_arrays=True)
        actual_type = parse_type('ARRAY<ARRAY<INT64>>')
        self.assertTrue(probed_type_matches(parsed[0].children[0], (parsed[1].values[0][0],), actual_type))
        self.assertFalse(probed_type_matches(parsed[0].children[0], (parsed[1].values[0][0],), parse_type('ARRAY<ARRAY<STRING>>')))
        actual = response([{'name':'f0_', 'type':'STRING', 'mode':'REPEATED'}], [{'f':[{'v':[{'v':[1,2]}, {'v':None}, {'v':[]}]}]}])
        self.assertTrue(compare_nested_response(actual, parsed, {0:actual_type}, []))
        actual['rows'][0]['f'][0]['v'][1]['v'] = []
        self.assertFalse(compare_nested_response(actual, parsed, {0:actual_type}, []))

        floats = parse_expected('ARRAY<STRUCT<ARRAY<>>>[{ARRAY<ARRAY<>>[ARRAY<DOUBLE>[1.5, NaN]]}]')
        float_type = parse_type('ARRAY<ARRAY<FLOAT64>>')
        values = (floats[1].values[0][0],)
        self.assertTrue(probed_type_matches(floats[0].children[0], values, float_type))
        actual['rows'][0]['f'][0]['v'] = [{'v': [1.5, 'NaN']}]
        self.assertTrue(compare_nested_response(actual, floats, {0:float_type}, []))
        actual['rows'][0]['f'][0]['v'][0]['v'][1] = 'Infinity'
        self.assertFalse(compare_nested_response(actual, floats, {0:float_type}, []))

    def test_visible_null_array_requires_null_and_element_type(self):
        typ, rows = parse_expected('ARRAY<STRUCT<ARRAY<>>>[{ARRAY<INT64>(NULL)}]', allow_null_arrays=True)
        actual = response([{'name':'f0_', 'type':'INTEGER', 'mode':'REPEATED'}], [{'f':[{'v':None}]}])
        self.assertTrue(compare_response(actual, (typ, visible_null_arrays(rows))))
        actual['rows'][0]['f'][0]['v'] = []
        self.assertFalse(compare_response(actual, (typ, visible_null_arrays(rows))))
        actual['rows'][0]['f'][0]['v'] = None
        actual['schema']['fields'][0]['type'] = 'STRING'
        self.assertFalse(compare_response(actual, (typ, visible_null_arrays(rows))))
        typ, rows = parse_expected('ARRAY<STRUCT<STRUCT<a ARRAY<INT64>>>>[{{ARRAY<INT64>(NULL)}}]', allow_null_arrays=True)
        actual = response([{'name':'f0_', 'type':'RECORD', 'fields':[{'name':'a','type':'INTEGER','mode':'REPEATED'}]}], [{'f':[{'v':{'f':[{'v':None}]}}]}])
        self.assertTrue(compare_response(actual, (typ, visible_null_arrays(rows))))
        actual['rows'][0]['f'][0]['v']['f'][0]['v'] = []
        self.assertFalse(compare_response(actual, (typ, visible_null_arrays(rows))))

    def test_tagged_vector_checks_float_elements_and_type(self):
        parsed = parse_expected("ARRAY<STRUCT<VECTOR>>[{VECTOR([1, 2])}]")
        field = {"name":"v", "type":"RECORD", "fields":[{"name":"__bq_vector", "type":"FLOAT", "mode":"REPEATED"}]}
        actual = response([field], [{"f":[{"v":{"f":[{"v":[{"v":"1"},{"v":"2"}]}]}}]}])
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"]["f"][0]["v"][1]["v"] = "3"
        self.assertFalse(compare_response(actual, parsed))
        field["fields"][0]["type"] = "INTEGER"
        self.assertFalse(compare_response(actual, parsed))

    def test_tagged_map_requires_exact_schema_and_unordered_entries(self):
        parsed = parse_expected('ARRAY<STRUCT<MAP<STRING, INT64>>>[{{"a": 1, "b": 2}}]')
        self.assertTrue(map_type_mapped(*parsed))
        field = {"name":"m", "type":"RECORD", "fields":[{"name":"__bq_map", "type":"RECORD", "mode":"REPEATED", "fields":[{"name":"key", "type":"STRING"}, {"name":"value", "type":"INTEGER"}]}]}
        actual = response([field], [{"f":[{"v":{"f":[{"v":[{"v":{"f":[{"v":"b"},{"v":"2"}]}},{"v":{"f":[{"v":"a"},{"v":"1"}]}}]}]}}]}])
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"]["f"][0]["v"][0]["v"]["f"][1]["v"] = "3"
        self.assertFalse(compare_response(actual, parsed))
        field["fields"][0]["name"] = "unrelated"
        self.assertFalse(compare_response(actual, parsed))

    def test_tagged_map_array_values_and_null_maps(self):
        parsed = parse_expected('ARRAY<STRUCT<MAP<STRING, ARRAY<INT64>>>>[{{"a": [1, 2]}}]')
        field = {"name":"m", "type":"RECORD", "fields":[{"name":"__bq_map", "type":"RECORD", "mode":"REPEATED", "fields":[{"name":"key", "type":"STRING"}, {"name":"value", "type":"INTEGER", "mode":"REPEATED"}]}]}
        actual = response([field], [{"f":[{"v":{"f":[{"v":[{"v":{"f":[{"v":"a"},{"v":[{"v":"1"},{"v":"2"}]}]}}]}]}}]}])
        self.assertTrue(compare_response(actual, parsed))
        null = parse_expected('ARRAY<STRUCT<MAP<STRING, ARRAY<INT64>>>>[{NULL}]')
        self.assertTrue(compare_response(response([field], [{"f":[{"v":None}]}]), null))
        self.assertFalse(compare_response(actual, null))

    def test_float_comparison_uses_upstream_ulp_margin(self):
        parsed = parse_expected("ARRAY<STRUCT<DOUBLE>>[{1}]")
        field = [{"name": "v", "type": "FLOAT"}]
        actual = 1.0
        for _ in range(16):
            actual = math.nextafter(actual, math.inf)
        self.assertTrue(compare_response(response(field, [{"f": [{"v": repr(actual)}]}]), parsed))
        actual = math.nextafter(actual, math.inf)
        self.assertFalse(compare_response(response(field, [{"f": [{"v": repr(actual)}]}]), parsed))
        zero = parse_expected("ARRAY<STRUCT<DOUBLE>>[{0}]")
        self.assertTrue(compare_response(response(field, [{"f": [{"v": "3e-15"}]}]), zero))
        self.assertFalse(compare_response(response(field, [{"f": [{"v": "1e-13"}]}]), zero))

    def test_assert_rows_modified_requires_exact_counts(self):
        expected = "ERROR: generic::out_of_range: ASSERT_ROWS_MODIFIED expected 1 rows modified, but found 2"
        actual = {"error": {"message": "ASSERT_ROWS_MODIFIED expected 1 rows modified, but found 2", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        actual["error"]["message"] = "ASSERT_ROWS_MODIFIED expected 1 rows modified, but found 3"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_negative_window_error_requires_exact_value(self):
        expected = "ERROR: generic::out_of_range: Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was -1"
        actual = {"error": {"message": "Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was -1", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was -2"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_json_update_error_requires_the_same_container_type(self):
        expected = "ERROR: generic::out_of_range: Cannot SET field of non-object JSON value."
        actual = {"error": {"message": "Cannot SET field of non-object JSON value", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Cannot SET array offset of non-array JSON value"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_map_null_element_error_is_not_a_duplicate_key(self):
        expected = "ERROR: generic::out_of_range: Struct element in MAP_FROM_ARRAY must not be NULL"
        actual = {"error": {"message": "MAP_FROM_ARRAY element is NULL", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Duplicate map key"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_time_window_errors_distinguish_argument_and_cause(self):
        expected = "ERROR: generic::out_of_range: Window size cannot be zero."
        actual = {"error": {"message": "Window size cannot be zero", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        for message in ("Window size cannot be negative", "Step size cannot be zero", "Invalid query"):
            actual["error"]["message"] = message
            self.assertFalse(verified_error(expected, 400, actual))

    def test_json_negative_offset_requires_exact_offset(self):
        expected = "ERROR: generic::out_of_range: Cannot SET negative offset of JSON array: -1"
        actual = {"error": {"message": "Cannot SET negative offset of JSON array: -1", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Cannot SET negative offset of JSON array: -2"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_null_array_probe_requires_stable_queries(self):
        expected = "ARRAY<STRUCT<ARRAY<INT64>>>[{ARRAY<INT64>(NULL)}]"
        self.assertTrue(null_array_probe_is_stable("SELECT CAST(NULL AS ARRAY<INT64>)", expected))
        for expression in ("RAND()", "GENERATE_UUID()", "CURRENT_TIMESTAMP()", "CURRENT_DATE", "SESSION_USER()"):
            self.assertFalse(null_array_probe_is_stable("SELECT " + expression, expected))
        self.assertFalse(null_array_probe_is_stable("SELECT [1]", expected + "\nNOTE: Reference implementation reports non-determinism."))

    def test_select_array_projection_verifies_each_row_and_type(self):
        parsed = parse_expected(
            "ARRAY<STRUCT<id INT64, ARRAY<>>>[unknown order: "
            "{1, ARRAY<INT64>(NULL)}, {2, ARRAY<INT64>[]}, {3, ARRAY<INT64>[4]}]",
            allow_null_arrays=True,
        )
        columns, checks, projected = select_array_projection(parsed)
        self.assertEqual(columns, ["__bq_col_0", "__bq_col_1"])
        self.assertEqual(checks, ["`__bq_col_1` IS NULL AS `__bq_array_null_1`"])
        actual = response(
            [{"name": "__bq_col_0", "type": "INTEGER"},
             {"name": "__bq_col_1", "type": "INTEGER", "mode": "REPEATED"},
             {"name": "__bq_array_null_1", "type": "BOOLEAN"}],
            [{"f": [{"v": "1"}, {"v": []}, {"v": "true"}]},
             {"f": [{"v": "2"}, {"v": []}, {"v": "false"}]},
             {"f": [{"v": "3"}, {"v": [{"v": "4"}]}, {"v": "false"}]}],
        )
        self.assertTrue(compare_response(actual, projected))
        actual["rows"][0]["f"][2]["v"] = "false"
        self.assertFalse(compare_response(actual, projected))
        actual["rows"][0]["f"][2]["v"] = "true"
        actual["schema"]["fields"][1]["type"] = "STRING"
        self.assertFalse(compare_response(actual, projected))

    def test_error_verification_requires_matching_category_and_reason(self):
        response = {
            "error": {
                "message": "Division by zero",
                "errors": [{"reason": "invalidQuery"}],
            }
        }
        self.assertTrue(
            verified_error(
                "ERROR: generic::out_of_range: division by zero: 1 / 0", 400, response
            )
        )
        self.assertFalse(
            verified_error("ERROR: generic::out_of_range: overflow", 400, response)
        )
        self.assertFalse(
            verified_error(
                "ERROR: generic::out_of_range: division by zero", 500, response
            )
        )
        response["error"]["message"] = "Invalid query"
        self.assertFalse(
            verified_error(
                "ERROR: generic::out_of_range: division by zero", 400, response
            )
        )

    def test_explicit_user_error_requires_matching_call_and_message(self):
        response = {"error": {"message": "custom error", "errors": [{"reason": "invalidQuery"}]}}
        expected = "ERROR: generic::out_of_range: custom error"
        self.assertTrue(verified_error(expected, 400, response, 'SELECT ERROR("custom error")'))
        for sql in ('SELECT ERROR("other")', 'SELECT SAFE.ERROR("custom error")',
                    'SELECT "ERROR(\'custom error\')"', 'SELECT `ERROR("custom error")`',
                    '-- ERROR("custom error")\nSELECT 1', '# ERROR("custom error")\nSELECT 1'):
            self.assertFalse(verified_error(expected, 400, response, sql))
        self.assertFalse(verified_error(expected, 500, response, 'SELECT ERROR("custom error")'))
        response["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, response, 'SELECT ERROR("custom error")'))

    def test_nested_assertion_and_payload_require_exact_values(self):
        response = {"error": {"message": "ASSERT_ROWS_MODIFIED expected 0 array elements modified, but found 3", "errors": [{"reason": "invalidQuery"}]}}
        expected = "ERROR: generic::out_of_range: ASSERT_ROWS_MODIFIED expected 0 array elements modified, but found 3"
        self.assertTrue(verified_error(expected, 400, response))
        self.assertFalse(verified_error(expected.replace("found 3", "found 4"), 400, response))
        response["error"]["message"] = "ASSERT_ROWS_MODIFIED must be non-NULL"
        self.assertTrue(verified_error("ERROR: generic::out_of_range: ASSERT_ROWS_MODIFIED must have a non-NULL argument", 400, response))
        response["error"]["message"] = "Assertion failed: value"
        self.assertTrue(verified_error("ERROR: generic::out_of_range: Assert failed: value", 400, response))
        self.assertFalse(verified_error("ERROR: generic::out_of_range: Assert failed: other", 400, response))

    def test_uint64_overflow_requires_out_of_range_value(self):
        response = {"error":{"message":"UINT64 cast out of range: 18446744073709551616", "errors":[{"reason":"invalidQuery"}]}}
        self.assertTrue(verified_error("ERROR: generic::out_of_range: uint64 overflow", 400, response))
        response["error"]["message"] = "UINT64 cast out of range: 18446744073709551615"
        self.assertFalse(verified_error("ERROR: generic::out_of_range: uint64 overflow", 400, response))

    def test_json_double_error_requires_matching_inexact_input(self):
        response = {"error": {"message": "JSON number cannot be converted to FLOAT64", "errors": [{"reason": "invalidQuery"}]}}
        expected = "ERROR: generic::out_of_range: JSON number: 18446744073709551615 cannot be converted to DOUBLE without loss of precision"
        sql = "SELECT FLOAT64(JSON '18446744073709551615', wide_number_mode=>'exact')"
        self.assertTrue(verified_error(expected, 400, response, sql))
        self.assertFalse(verified_error(expected, 400, response, sql.replace("exact", "round")))
        self.assertFalse(verified_error(expected, 400, response, sql.replace("51615", "51614")))
        self.assertFalse(verified_error(expected.replace("18446744073709551615", "1"), 400, response, sql.replace("18446744073709551615", "1")))

    def test_array_errors_require_exact_cause_and_index(self):
        actual = {"error": {"message": "ARRAY_ZIP arrays must have equal lengths in STRICT mode", "errors": [{"reason": "invalidQuery"}]}}
        expected = "ERROR: generic::out_of_range: Unequal array length in ARRAY_ZIP using STRICT mode"
        self.assertTrue(verified_error(expected, 400, actual))
        self.assertFalse(verified_error(expected, 500, actual))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual))
        actual["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Array index -1 is out of bounds"
        self.assertTrue(verified_error("ERROR: generic::out_of_range: Array index -1 is out of bounds", 400, actual))
        self.assertFalse(verified_error("ERROR: generic::out_of_range: Array index 2 is out of bounds", 400, actual))
        actual["error"]["errors"][0]["reason"] = "invalid"
        self.assertFalse(verified_error("ERROR: generic::out_of_range: Array index -1 is out of bounds", 400, actual))

    def test_overlapping_json_update_error_requires_exact_reason(self):
        expected = "ERROR: generic::out_of_range: Multiple updates to overlapping paths are not allowed."
        actual = {"error": {"message": "Overlapping update targets", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        self.assertFalse(verified_error(expected, 500, actual))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual))
        actual["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Overlapping update targets"
        actual["error"]["errors"][0]["reason"] = "invalid"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_update_join_duplicate_match_error(self):
        expected = "ERROR: generic::out_of_range: UPDATE with join requires that each row of the table being updated correspond with at most one joined row that matches the WHERE clause"
        actual = {"error": {"message": "UPDATE/MERGE must match at most one source row for each target row", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        self.assertFalse(verified_error(expected, 500, actual))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual))
        actual["error"]["message"] = "Invalid query"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "UPDATE/MERGE must match at most one source row for each target row"
        actual["error"]["errors"][0]["reason"] = "invalid"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_empty_timezone_error_requires_exact_reason(self):
        expected = "ERROR: generic::out_of_range: Invalid empty time zone"
        actual = {"error": {"message": "Invalid empty time zone", "errors": [{"reason": "invalidQuery"}]}}
        self.assertTrue(verified_error(expected, 400, actual))
        self.assertFalse(verified_error(expected, 500, actual))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual))
        actual["error"]["message"] = "Invalid time zone"
        self.assertFalse(verified_error(expected, 400, actual))
        actual["error"]["message"] = "Invalid empty time zone"
        actual["error"]["errors"][0]["reason"] = "invalid"
        self.assertFalse(verified_error(expected, 400, actual))

    def test_empty_array_function_error_requires_matching_operation(self):
        def actual(message):
            return {"error": {"message": message, "errors": [{"reason": "invalidQuery"}]}}
        first = "ARRAY_FIRST cannot get the first element of an empty array"
        last = "ARRAY_LAST cannot get the last element of an empty array"
        expected = f"ERROR: generic::out_of_range: {first}"
        self.assertTrue(verified_error(expected, 400, actual(first)))
        self.assertFalse(verified_error(expected, 400, actual(last)))
        self.assertFalse(verified_error(expected, 400, actual("Invalid query")))
        self.assertFalse(verified_error(expected, 500, actual(first)))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual(first)))

    def test_int64_overflow_requires_out_of_range_int64(self):
        def actual(message):
            return {"error": {"message": message, "errors": [{"reason": "invalidQuery"}]}}
        expected = "ERROR: generic::out_of_range: int64 overflow"
        self.assertTrue(verified_error(expected, 400, actual("INT64 cast out of range: 9223372036854775808")))
        self.assertTrue(verified_error(expected, 400, actual("INT64 cast out of range: -9223372036854775809")))
        self.assertFalse(verified_error(expected, 400, actual("INT64 cast out of range: 9223372036854775807")))
        self.assertFalse(verified_error(expected, 400, actual("UINT64 cast out of range: -1")))
        self.assertFalse(verified_error(expected, 400, actual("Invalid query")))
        self.assertFalse(verified_error(expected, 500, actual("INT64 cast out of range: 9223372036854775808")))
        self.assertFalse(verified_error(expected.replace("out_of_range", "invalid_argument"), 400, actual("INT64 cast out of range: 9223372036854775808")))
        expected = "ERROR: generic::out_of_range: uint64 overflow"
        self.assertTrue(verified_error(expected, 400, actual("UINT64 sum overflow: 18446744073709551616")))
        self.assertFalse(verified_error(expected, 400, actual("UINT64 cast out of range: -1")))
        self.assertFalse(verified_error(expected, 400, actual("UINT64 sum overflow: 18446744073709551615")))
        self.assertFalse(verified_error(expected, 400, actual("INT64 cast out of range: -1")))

    def test_civil_time_preserves_precision(self):
        parsed = parse_expected(
            "ARRAY<STRUCT<DATETIME>>[{2006-01-02 03:04:05.123456789}]"
        )
        actual = response(
            [{"type": "DATETIME"}], [{"f": [{"v": "2006-01-02T03:04:05.1234567890"}]}]
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "2006-01-02T03:04:05.123456"
        self.assertFalse(compare_response(actual, parsed))

    def test_null_array_expected_type(self):
        expected = parse_null_array_expected(
            "ARRAY<STRUCT<ARRAY<>>>[{ARRAY<INT64>(NULL)}]"
        )
        self.assertTrue(
            schema_matches(expected, {"type": "INTEGER", "mode": "REPEATED"})
        )
        self.assertFalse(
            schema_matches(expected, {"type": "STRING", "mode": "REPEATED"})
        )

    def test_null_struct_array_requires_matching_field_names_and_types(self):
        expected = parse_null_array_expected("ARRAY<STRUCT<ARRAY<>>>[{ARRAY<STRUCT<a INT64, b STRING>>(NULL)}]")
        actual = {"type": "RECORD", "mode": "REPEATED", "fields": [{"name":"a", "type":"INTEGER"}, {"name":"b", "type":"STRING"}]}
        self.assertTrue(schema_matches(expected, actual))
        actual["fields"][0]["name"] = "wrong"
        self.assertFalse(schema_matches(expected, actual))
        actual["fields"][0]["name"] = "a"
        actual["fields"][1]["type"] = "INTEGER"
        self.assertFalse(schema_matches(expected, actual))

    def test_null_array_response_requires_null_and_aliases(self):
        expected = parse_null_array_expected("ARRAY<STRUCT<ARRAY<>>>[{ARRAY<STRUCT<a INT64, b STRING>>(NULL)}]")
        result = response([{"name":"__bq_is_null", "type":"BOOLEAN"}, {"name":"__bq_null_array", "type":"RECORD", "mode":"REPEATED", "fields":[{"name":"a", "type":"INTEGER"}, {"name":"b", "type":"STRING"}]}], [{"f":[{"v":"true"}, {"v":[]}]}])
        self.assertTrue(compare_null_array_response(result, expected))
        result["rows"] = []
        self.assertFalse(compare_null_array_response(result, expected))
        result["rows"] = [{"f":[{"v":"true"}, {"v":[]}]}, {"f":[{"v":"true"}, {"v":[]}]}]
        self.assertFalse(compare_null_array_response(result, expected))
        result["rows"] = [{"f":[{"v":"true"}, {"v":[]}]}]
        result["schema"]["fields"].append({"name":"extra", "type":"INTEGER"})
        self.assertFalse(compare_null_array_response(result, expected))
        result["schema"]["fields"].pop()
        result["rows"][0]["f"][0]["v"] = "false"
        self.assertFalse(compare_null_array_response(result, expected))
        result["rows"][0]["f"][0]["v"] = "true"
        result["schema"]["fields"][1]["name"] = "wrong"
        self.assertFalse(compare_null_array_response(result, expected))
        result["schema"]["fields"][1]["name"] = "__bq_null_array"
        result["schema"]["fields"][1]["fields"][0]["name"] = "wrong"
        self.assertFalse(compare_null_array_response(result, expected))

    def test_json_null_is_distinct_from_sql_null(self):
        parsed = parse_expected("ARRAY<STRUCT<JSON, JSON>>[{null, NULL}]")
        actual = response(
            [{"type": "JSON"}, {"type": "JSON"}],
            [{"f": [{"v": "null"}, {"v": None}]}],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = None
        self.assertFalse(compare_response(actual, parsed))
        parsed = parse_expected('ARRAY<STRUCT<JSON>>[{{"a":[true, 0]}}]')
        actual = response([{"type": "JSON"}], [{"f": [{"v": '{"a":[1, false]}'}]}])
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = '{"a":[true, NaN]}'
        self.assertFalse(compare_response(actual, parsed))
        with self.assertRaises(Unsupported):
            parse_expected('ARRAY<STRUCT<JSON>>[{{"a": Infinity}}]')

    def test_dml_state_checks_names_types_and_values(self):
        count, parsed, returning = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>{2, "
            'ARRAY<STRUCT<id INT64, value STRING>>[unknown order: {1, "x"}, {2, NULL}]}'
        )
        self.assertEqual(count, 2)
        self.assertIsNone(returning)
        actual = response(
            [{"name": "id", "type": "INTEGER"}, {"name": "value", "type": "STRING"}],
            [{"f": [{"v": "2"}, {"v": None}]}, {"f": [{"v": "1"}, {"v": "x"}]}],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["schema"]["fields"][1]["name"] = "other"
        self.assertFalse(compare_response(actual, parsed))
        with self.assertRaises(Unsupported):
            parse_dml_expected(
                "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>{0, NULL}"
            )

    def test_dml_affected_rows_are_required_and_exact(self):
        self.assertTrue(dml_affected_rows_match({"numDmlAffectedRows": "2"}, 2))
        for value in (None, "1", "2.0", "-2", True, []):
            self.assertFalse(dml_affected_rows_match({"numDmlAffectedRows": value}, 2))
        self.assertFalse(dml_affected_rows_match({}, 2))

    def test_dml_state_distinguishes_null_and_empty_arrays(self):
        count, parsed, _ = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>{1, "
            "ARRAY<STRUCT<id INT64, a ARRAY<>>>[unknown order: "
            "{1, ARRAY<INT64>(NULL)}, {2, ARRAY<INT64>[]}, {3, ARRAY<INT64>[4, 5]}]}"
        )
        self.assertEqual(count, 1)
        checks, parsed = dml_state_projection(parsed)
        self.assertEqual(checks, ["`a` IS NULL AS `__bq_array_null_1`"])
        actual = response(
            [
                {"name": "id", "type": "INTEGER"},
                {"name": "a", "type": "INTEGER", "mode": "REPEATED"},
                {"name": "__bq_array_null_1", "type": "BOOLEAN"},
            ],
            [
                {"f": [{"v": "1"}, {"v": []}, {"v": "true"}]},
                {"f": [{"v": "2"}, {"v": []}, {"v": "false"}]},
                {"f": [{"v": "3"}, {"v": [{"v": "4"}, {"v": "5"}]}, {"v": "false"}]},
            ],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][2]["v"] = "false"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][2]["v"] = "true"
        actual["rows"][2]["f"][1]["v"][1]["v"] = "6"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][2]["f"][1]["v"][1]["v"] = "5"
        actual["schema"]["fields"][1]["type"] = "STRING"
        self.assertFalse(compare_response(actual, parsed))
        with self.assertRaises(Unsupported):
            dml_state_projection(
                parse_dml_expected(
                    "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>"
                    "{0, ARRAY<STRUCT<a ARRAY<>>>[]}"
                )[1]
            )

    def test_dml_null_arrays_without_markers_are_unverified(self):
        _, _, returning = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>, returning_rows ARRAY<>>"
            "{1, ARRAY<STRUCT<id INT64>>[{1}], "
            "ARRAY<STRUCT<a ARRAY<INT64>>>[{ARRAY<INT64>(NULL)}]}"
        )
        actual = response(
            [{"name": "a", "type": "INTEGER", "mode": "REPEATED"}],
            [{"f": [{"v": []}]}],
        )
        with self.assertRaises(Unsupported):
            compare_response(actual, returning)
        _, parsed, _ = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>{1, "
            "ARRAY<STRUCT<s STRUCT<a ARRAY<INT64>>>>[{{ARRAY<INT64>(NULL)}}]}"
        )
        _, parsed = dml_state_projection(parsed)
        actual = response(
            [{"name": "s", "type": "RECORD", "fields": [
                {"name": "a", "type": "INTEGER", "mode": "REPEATED"}
            ]}],
            [{"f": [{"v": {"f": [{"v": []}]}}]}],
        )
        with self.assertRaises(Unsupported):
            compare_response(actual, parsed)

    def test_nested_struct_array_parameters(self):
        field = {
            "name": "items", "type": "RECORD", "mode": "REPEATED",
            "fields": [
                {"name": "id", "type": "INTEGER"},
                {"name": "nested", "type": "RECORD", "fields": [
                    {"name": "label", "type": "STRING"},
                    {"name": "values", "type": "INTEGER", "mode": "REPEATED"},
                ]},
            ],
        }
        cell = {"v": [
            {"v": {"f": [{"v": "1"}, {"v": {"f": [
                {"v": "ok"}, {"v": [{"v": "2"}, {"v": None}]},
            ]}}]}},
            {"v": None},
        ]}
        parameter = parameter_from_field(field, cell, "unused")
        self.assertEqual(parameter["parameterType"]["arrayType"]["type"], "STRUCT")
        rows = parameter["parameterValue"]["arrayValues"]
        self.assertEqual(rows[0]["structValues"]["id"], {"value": "1"})
        self.assertEqual(rows[0]["structValues"]["nested"]["structValues"]["values"],
                         {"arrayValues": [{"value": "2"}, {"value": None}]})
        self.assertEqual(rows[1], {"value": None})
        self.assertEqual(parameter_from_field(field, {"v": []}, "ARRAY<STRUCT<id INT64>>[] items")["parameterValue"], {"arrayValues": []})
        self.assertEqual(parameter_from_field(field, {"v": []}, "CAST(NULL AS ARRAY<STRUCT<id INT64>>) items")["parameterValue"], {"value": None})
        cell["v"][0]["v"]["f"][1]["v"]["f"][1]["v"] = []
        with self.assertRaises(Unsupported):
            parameter_from_field(field, cell, "unused")

    def test_scalar_and_type(self):
        parsed = parse_expected('ARRAY<STRUCT<INT64, STRING>>[{2, "a"}]')
        actual = response(
            [{"type": "INTEGER"}, {"type": "STRING"}], [{"f": [{"v": "2"}, {"v": "a"}]}]
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["schema"]["fields"][0]["type"] = "FLOAT"
        self.assertFalse(compare_response(actual, parsed))

    def test_timestamp_parameter_converts_epoch_seconds_exactly(self):
        field = {"name": "t", "type": "TIMESTAMP"}
        for value, expected in [
            ("0.123456000", "1970-01-01T00:00:00.123456+00:00"),
            ("-0.000001000", "1969-12-31T23:59:59.999999+00:00"),
            ("-62135596800.000000000", "0001-01-01T00:00:00.000000+00:00"),
        ]:
            parameter = parameter_from_field(field, {"v": value}, "unused")
            self.assertEqual(parameter["parameterValue"], {"value": expected})
        with self.assertRaises(Unsupported):
            parameter_from_field(field, {"v": "0.000000001"}, "unused")

    def test_adapter_unsigned_literal_parameter_requires_exact_source_and_value(self):
        field = {"name": "p", "type": "BIGNUMERIC", "mode": "NULLABLE"}
        cell = {"v": "18446744073709551615"}
        directive = "18446744073709551615 AS p"
        result = parameter_from_field(field, cell, directive, True)
        self.assertEqual(result["parameterType"], {"type":"UINT64"})
        self.assertEqual(result["parameterValue"], {"value":"18446744073709551615"})
        self.assertEqual(parameter_from_field(field, cell, directive)["parameterType"], {"type":"BIGNUMERIC"})
        self.assertEqual(parameter_from_field(field, cell, "CAST(18446744073709551615 AS BIGNUMERIC) AS p", True)["parameterType"], {"type":"BIGNUMERIC"})
        self.assertEqual(parameter_from_field(field, cell, "18446744073709551614 AS p", True)["parameterType"], {"type":"BIGNUMERIC"})
        field = {"name": "p", "type": "INTEGER", "mode": "NULLABLE"}
        result = parameter_from_field(field, {"v": None}, "CAST(NULL AS UINT64) p", True)
        self.assertEqual(result["parameterType"], {"type": "UINT64"})
        self.assertEqual(result["parameterValue"], {"value": None})
        result = parameter_from_field(field, {"v": "2"}, "CAST(2 AS UINT64) p", True)
        self.assertEqual(result["parameterType"], {"type": "UINT64"})

    def test_timestamp_comparison_keeps_microseconds_at_datetime_limits(self):
        field = [{"type": "TIMESTAMP"}]
        expected = parse_expected("ARRAY<STRUCT<TIMESTAMP>>[{9999-12-31 23:59:59.999999+00}]")
        self.assertTrue(compare_response(response(field, [{"f": [{"v": "253402300799.999999"}]}]), expected))
        self.assertFalse(compare_response(response(field, [{"f": [{"v": "253402300799.999998"}]}]), expected))
        expected = parse_expected("ARRAY<STRUCT<TIMESTAMP>>[{1969-12-31 23:59:59.999999+00}]")
        self.assertTrue(compare_response(response(field, [{"f": [{"v": "-0.000001"}]}]), expected))

    def test_interval_components_and_precision_are_exact(self):
        parsed = parse_expected("ARRAY<STRUCT<INTERVAL, INTERVAL>>[{-1-2 3 -0:0:0.000000001, 0-0 0 24:0:0}]")
        actual = response([{"type": "INTERVAL"}, {"type": "INTERVAL"}],
                          [{"f": [{"v": "-1-2 3 -0:00:00.000000001"}, {"v": "0-0 0 24:00:00"}]}])
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "-1-2 3 0:00:00"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "-1-2 3 -0:00:00.000000001"
        actual["rows"][0]["f"][1]["v"] = "0-0 1 0:00:00"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][1]["v"] = "0-0 0 24:00:00"
        actual["schema"]["fields"][1]["type"] = "STRING"
        self.assertFalse(compare_response(actual, parsed))
        with self.assertRaises(Unsupported):
            parse_expected("ARRAY<STRUCT<INTERVAL>>[{0-0 0 0:0:0.0000000001}]")

    def test_special_field_names_remain_checked(self):
        self.assertEqual(explicit_aliases("SELECT 1 AS `a b`, 2 AS c"), ["a b", "c"])
        with self.assertRaises(Unsupported):
            explicit_aliases(r"SELECT 1 AS `a\`b`")
        parsed = parse_expected('ARRAY<STRUCT<GROUPING SETS INT64, b.c JSON>>[{1, {"x":2}}]')
        actual = response(
            [{"name": "GROUPING SETS", "type": "INTEGER"}, {"name": "b.c", "type": "JSON"}],
            [{"f": [{"v": "1"}, {"v": '{"x":2}'}]}],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["schema"]["fields"][0]["name"] = "GROUPING"
        self.assertFalse(compare_response(actual, parsed))
        actual["schema"]["fields"][0]["name"] = "GROUPING SETS"
        actual["schema"]["fields"][1]["type"] = "STRING"
        self.assertFalse(compare_response(actual, parsed))
        nested = parse_expected("ARRAY<STRUCT<parent STRUCT<a b INT64>>>[{{1}}]")
        actual = response([{"name": "parent", "type": "RECORD", "fields": [{"name": "a b", "type": "INTEGER"}]}], [{"f": [{"v": {"f": [{"v": "1"}]}}]}])
        self.assertTrue(compare_response(actual, nested, ["parent", "a b"]))
        actual["schema"]["fields"][0]["fields"][0]["name"] = "wrong"
        self.assertFalse(compare_response(actual, nested, ["parent", "a b"]))

    def test_dml_returning_requires_typed_rows_and_names(self):
        count, table, returning = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>, returning_rows ARRAY<>>"
            "{1, ARRAY<STRUCT<id INT64>>[{7}], "
            'ARRAY<STRUCT<value STRING>>[{"x"}]}'
        )
        self.assertEqual(count, 1)
        state = response([{"name": "id", "type": "INTEGER"}], [{"f": [{"v": "7"}]}])
        result = response([{"name": "value", "type": "STRING"}], [{"f": [{"v": "x"}]}])
        self.assertTrue(compare_response(state, table))
        self.assertTrue(compare_response(result, returning))
        result["rows"][0]["f"][0]["v"] = "wrong"
        self.assertFalse(compare_response(result, returning))
        result["rows"][0]["f"][0]["v"] = "x"
        result["schema"]["fields"][0]["type"] = "BYTES"
        self.assertFalse(compare_response(result, returning))
        result["schema"]["fields"][0]["type"] = "STRING"
        result["schema"]["fields"][0]["name"] = "wrong"
        self.assertFalse(compare_response(result, returning))

    def test_dml_scalar_value_table_and_nondeterminism_note(self):
        count, parsed, returning = parse_dml_expected(
            "STRUCT<num_rows_modified INT64, all_rows ARRAY<>>{1, "
            "ARRAY<INT64>[unknown order:10, NULL, 20]}\n"
            "NOTE: Reference implementation reports non-determinism."
        )
        self.assertEqual(count, 1)
        self.assertIsNone(returning)
        result = response([{"name": "value", "type": "INTEGER"}], [
            {"f": [{"v": "20"}]}, {"f": [{"v": None}]}, {"f": [{"v": "10"}]}
        ])
        self.assertTrue(compare_response(result, parsed))
        result["rows"][2]["f"][0]["v"] = "11"
        self.assertFalse(compare_response(result, parsed))
        result["rows"][2]["f"][0]["v"] = "10"
        result["schema"]["fields"][0]["type"] = "STRING"
        self.assertFalse(compare_response(result, parsed))

    def test_expected_leading_comments_do_not_change_values(self):
        expected = "# reference comment\nARRAY<STRUCT<STRING>>[{\"# value\"}]"
        row_type, rows = parse_expected(expected)
        result = response([{"name": "value", "type": "STRING"}], [{"f": [{"v": "# value"}]}])
        self.assertTrue(compare_response(result, (row_type, rows)))
        result["rows"][0]["f"][0]["v"] = "different"
        self.assertFalse(compare_response(result, (row_type, rows)))

    def test_verified_json_and_separator_errors_are_specific(self):
        def error(message):
            return {"error": {"message": message, "errors": [{"reason": "invalidQuery"}]}}

        json_expected = "ERROR: generic::out_of_range: The provided JSON input is not an integer"
        self.assertTrue(verified_error(json_expected, 400, error("JSON input is not an integer")))
        self.assertFalse(verified_error(json_expected, 400, error("JSON number has a fractional part")))
        self.assertFalse(verified_error(json_expected, 500, error("JSON input is not an integer")))
        wrong_reason = error("JSON input is not an integer")
        wrong_reason["error"]["errors"][0]["reason"] = "notFound"
        self.assertFalse(verified_error(json_expected, 400, wrong_reason))
        for kind, number in [("int32", "2147483648"), ("uint32", "-1"), ("uint64", "1e100")]:
            expected = f"ERROR: generic::out_of_range: The provided JSON number: {number} cannot be converted to an {kind}"
            self.assertTrue(verified_error(expected, 400, error(f"JSON number is out of {kind.upper()} range")))
            self.assertFalse(verified_error(expected, 400, error("JSON number is out of INT64 range")))
            self.assertFalse(verified_error(expected, 400, error("Invalid query")))
            self.assertFalse(verified_error(expected, 500, error(f"JSON number is out of {kind.upper()} range")))
        fractional_width = "ERROR: generic::out_of_range: The provided JSON number: 1.5 cannot be converted to an uint32"
        self.assertTrue(verified_error(fractional_width, 400, error("JSON number has a fractional part")))
        self.assertFalse(verified_error(fractional_width, 400, error("JSON number is out of UINT32 range")))
        utf8 = "ERROR: generic::out_of_range: Invalid cast of bytes to UTF8 string"
        ascii_error = "ERROR: generic::out_of_range: Failed to decode invalid ASCII string"
        self.assertTrue(verified_error(utf8, 400, error("Invalid UTF-8 bytes")))
        self.assertTrue(verified_error(ascii_error, 400, error("Invalid ASCII input")))
        self.assertFalse(verified_error(utf8, 400, error("Invalid ASCII input")))
        self.assertFalse(verified_error(ascii_error, 400, error("Invalid query")))
        cast_range = "ERROR: generic::out_of_range: uint32 out of range: -1"
        self.assertTrue(verified_error(cast_range, 400, error("UINT32 cast out of range: -1")))
        self.assertFalse(verified_error(cast_range, 400, error("UINT32 cast out of range: -2")))
        self.assertFalse(verified_error(cast_range, 400, error("INT32 cast out of range: -1")))
        self.assertFalse(verified_error(cast_range, 400, error("Invalid query")))
        self.assertFalse(verified_error(cast_range, 500, error("UINT32 cast out of range: -1")))
        nested_null = "ERROR: generic::out_of_range: Cannot execute a nested DELETE statement on a NULL array value"
        self.assertTrue(verified_error(nested_null, 400, error("Cannot execute nested DELETE on NULL array")))
        self.assertFalse(verified_error(nested_null, 400, error("Cannot execute nested UPDATE on NULL array")))
        self.assertFalse(verified_error(nested_null, 400, error("Invalid query")))
        self.assertFalse(verified_error(nested_null, 500, error("Cannot execute nested DELETE on NULL array")))
        zero_step = "ERROR: generic::out_of_range: Sequence step cannot be 0."
        self.assertTrue(verified_error(zero_step, 400, error("Sequence step cannot be 0")))
        self.assertFalse(verified_error(zero_step, 400, error("Invalid query")))
        self.assertFalse(verified_error(zero_step, 500, error("Sequence step cannot be 0")))
        nonfinite = "ERROR: generic::out_of_range: NaN is not a valid JSON number"
        self.assertTrue(verified_error(nonfinite, 400, error("NaN is not a valid JSON number")))
        self.assertFalse(verified_error(nonfinite, 400, error("Infinity is not a valid JSON number")))
        self.assertFalse(verified_error(nonfinite, 400, error("Invalid query")))
        self.assertFalse(verified_error(nonfinite, 500, error("NaN is not a valid JSON number")))
        float_overflow = "ERROR: generic::out_of_range: JSON number: 1e100 cannot be converted to FLOAT"
        float_inexact = "ERROR: generic::out_of_range: JSON number: 16777217 cannot be converted to FLOAT without loss of precision"
        self.assertTrue(verified_error(float_overflow, 400, error("JSON number is out of FLOAT range")))
        self.assertTrue(verified_error(float_inexact, 400, error("JSON number loses FLOAT precision")))
        self.assertFalse(verified_error(float_overflow, 400, error("Invalid query")))
        self.assertFalse(verified_error(float_inexact, 400, error("JSON number is out of FLOAT range")))
        self.assertFalse(verified_error(float_overflow, 500, error("JSON number is out of FLOAT range")))
        fractional = "ERROR: generic::out_of_range: The provided JSON number: 1.1 cannot be converted to an int64"
        overflow = "ERROR: generic::out_of_range: The provided JSON number: 1e100 cannot be converted to an int64"
        self.assertTrue(verified_error(fractional, 400, error("JSON number has a fractional part")))
        self.assertFalse(verified_error(fractional, 400, error("JSON number is out of INT64 range")))
        self.assertTrue(verified_error(overflow, 400, error("JSON number is out of INT64 range")))
        self.assertFalse(verified_error(overflow, 400, error("JSON number has a fractional part")))
        self.assertFalse(verified_error(overflow, 400, error("Invalid query")))
        self.assertFalse(verified_error(overflow, 500, error("JSON number is out of INT64 range")))
        for kind in ("array", "boolean", "string", "number"):
            article = "an" if kind == "array" else "a"
            expected = f"ERROR: generic::out_of_range: The provided JSON input is not {article} {kind}"
            message = f"JSON input is not {article} {kind}"
            self.assertTrue(verified_error(expected, 400, error(message)))
            self.assertFalse(verified_error(expected, 400, error("Invalid query")))
            self.assertFalse(verified_error(expected, 400, error("JSON input is not an integer")))
            self.assertFalse(verified_error(expected, 500, error(message)))
            wrong_reason = error(message)
            wrong_reason["error"]["errors"][0]["reason"] = "notFound"
            self.assertFalse(verified_error(expected, 400, wrong_reason))
        separator = "ERROR: generic::out_of_range: Illegal NULL separator in STRING_AGG"
        self.assertTrue(verified_error(separator, 400, error("Illegal NULL separator in STRING_AGG")))
        self.assertFalse(verified_error(separator, 400, error("Invalid query")))
        strict = "ERROR: generic::out_of_range: Unnested arrays under STRICT mode must have equal lengths"
        self.assertTrue(verified_error(strict, 400, error("Unnested arrays under STRICT mode must have equal lengths")))
        self.assertFalse(verified_error(strict, 400, error("ARRAY_ZIP arrays must have equal lengths in STRICT mode")))

    def test_unordered_array_and_nested_struct(self):
        parsed = parse_expected(
            'ARRAY<STRUCT<STRUCT<a INT64, b ARRAY<>>>>[{{7, ARRAY<STRING>[unknown order:"x", "y"]}}]'
        )
        actual = response(
            [
                {
                    "type": "RECORD",
                    "fields": [
                        {"name": "a", "type": "INTEGER"},
                        {"name": "b", "type": "STRING", "mode": "REPEATED"},
                    ],
                }
            ],
            [{"f": [{"v": {"f": [{"v": "7"}, {"v": [{"v": "y"}, {"v": "x"}]}]}}]}],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"]["f"][1]["v"][0]["v"] = "z"
        self.assertFalse(compare_response(actual, parsed))

    def test_bytes_and_null_type(self):
        parsed = parse_expected('ARRAY<STRUCT<BYTES, INT64>>[{b"\\xff", NULL}]')
        actual = response(
            [{"type": "BYTES"}, {"type": "INTEGER"}],
            [{"f": [{"v": "/w=="}, {"v": None}]}],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["schema"]["fields"][1]["type"] = "STRING"
        self.assertFalse(compare_response(actual, parsed))

    def test_multiline_result_envelope(self):
        parsed = parse_expected("ARRAY<STRUCT<INT64>>\n[unknown order: {1}]")
        self.assertTrue(
            compare_response(
                response([{"type": "INTEGER"}], [{"f": [{"v": "1"}]}]), parsed
            )
        )
        with self.assertRaises(Unsupported):
            parse_expected("ARRAY<STRUCT<INT64>>[{1}]\n[feature=condition]")

    def test_empty_results_check_schema(self):
        parsed = parse_expected("ARRAY<STRUCT<INT64>>[]")
        self.assertTrue(compare_response(response([{"type": "INTEGER"}], []), parsed))
        self.assertFalse(compare_response(response([{"type": "STRING"}], []), parsed))
        parsed = parse_expected("ARRAY<STRUCT<ARRAY<>>>[{ARRAY<INT64>[]}] ")
        actual = response(
            [{"type": "STRING", "mode": "REPEATED"}], [{"f": [{"v": []}]}]
        )
        self.assertFalse(compare_response(actual, parsed))

    def test_float32_and_nondeterministic_golden(self):
        parsed = parse_expected(
            "ARRAY<STRUCT<FLOAT>>[{0.1}]\nNOTE: Reference implementation reports non-determinism."
        )
        actual = response([{"type": "FLOAT"}], [{"f": [{"v": "0.10000000149011612"}]}])
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "0.1001"
        self.assertFalse(compare_response(actual, parsed))

    def test_range_boundaries_and_element_type(self):
        parsed = parse_expected(
            "ARRAY<STRUCT<RANGE<DATE>>>[{[NULL, 2024-02-29)}, {[2024-03-01, NULL)}, {NULL}]"
        )
        field = {"type": "RANGE", "rangeElementType": {"type": "DATE"}}
        actual = response(
            [field],
            [
                {"f": [{"v": "[UNBOUNDED, 2024-02-29)"}]},
                {"f": [{"v": "[2024-03-01, UNBOUNDED)"}]},
                {"f": [{"v": None}]},
            ],
        )
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "[2024-01-01, 2024-02-29)"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "[UNBOUNDED, 2024-02-28)"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "[UNBOUNDED, invalid)"
        self.assertFalse(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "[UNBOUNDED, 2024-02-29)"
        field["rangeElementType"]["type"] = "DATETIME"
        self.assertFalse(compare_response(actual, parsed))

    def test_timestamp_range_uses_exact_utc_boundaries(self):
        parsed = parse_expected(
            "ARRAY<STRUCT<RANGE<TIMESTAMP>>>[{[2020-01-01 12:00:00.000001+02, NULL)}]"
        )
        field = {"type": "RANGE", "rangeElementType": {"type": "TIMESTAMP"}}
        actual = response([field], [{"f": [{"v": "[1577872800.000001, UNBOUNDED)"}]}])
        self.assertTrue(compare_response(actual, parsed))
        actual["rows"][0]["f"][0]["v"] = "[1577872800.000002, UNBOUNDED)"
        self.assertFalse(compare_response(actual, parsed))

    def test_array_parameter_encoding_requires_nullness_evidence(self):
        field = {"name": "arr", "type": "INTEGER", "mode": "REPEATED"}
        expected_type = {"type": "ARRAY", "arrayType": {"type": "INT64"}}
        result = parameter_from_field(field, {"v": [{"v": "1"}, {"v": None}]}, "[1,NULL] AS arr")
        self.assertEqual(parameter_from_field(field, {"v": None}, "CAST(NULL AS ARRAY<INT64>) AS arr")["parameterValue"], {"value": None})
        self.assertEqual(result["parameterType"], expected_type)
        self.assertEqual(result["parameterValue"], {"arrayValues": [{"value": "1"}, {"value": None}]})
        self.assertEqual(parameter_from_field(field, {"v": []}, "CAST(NULL AS ARRAY<INT64>) AS arr")["parameterValue"], {"value": None})
        self.assertEqual(parameter_from_field(field, {"v": []}, "ARRAY<INT64>[] AS arr")["parameterValue"], {"arrayValues": []})
        with self.assertRaises(Unsupported):
            parameter_from_field(field, {"v": []}, "some_function() AS arr")
        with self.assertRaises(Unsupported):
            parameter_from_field({**field, "type": "RECORD"}, {"v": []}, "[] AS arr")

    def test_string_array_literal_parameter_is_exact_and_conservative(self):
        result = string_array_literal_parameter("ARRAY<STRING>['σ','π',NULL] AS a")
        self.assertEqual(result, {"name":"a", "parameterType":{"type":"ARRAY","arrayType":{"type":"STRING"}}, "parameterValue":{"arrayValues":[{"value":"σ"},{"value":"π"},{"value":None}]}})
        for directive in (r"ARRAY<STRING>['\n',NULL] a", "ARRAY<STRING>['a''b',NULL] a", "ARRAY<INT64>[1,NULL] a", "ARRAY<STRING>['x',NULL] a, 1 b"):
            with self.assertRaises(Unsupported):
                string_array_literal_parameter(directive)

    def test_incomplete_and_ambiguous(self):
        parsed = parse_expected("ARRAY<STRUCT<INT64>>[{1}]")
        with self.assertRaises(Unsupported):
            compare_response({"jobComplete": False}, parsed)
        with self.assertRaises(Unsupported):
            parse_expected("ARRAY<STRUCT<ARRAY<>>>[{ARRAY<INT64>(NULL)}]")


if __name__ == "__main__":
    unittest.main()

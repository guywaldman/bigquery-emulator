import unittest

from scalar_values import cpp_string_bytes_comparison


class ScalarValuesTest(unittest.TestCase):
    def test_repeat_bytes_requires_bytes_and_exact_payload(self):
        args = [("BYTES", "abc"), ("INTEGER", 2)]
        expected = ("STRING", "abcabc")
        compare = lambda typ, value: cpp_string_bytes_comparison(
            "repeat", args, expected, typ, value, False
        )
        self.assertTrue(compare("BYTES", "YWJjYWJj"))
        self.assertFalse(compare("STRING", "abcabc"))
        self.assertFalse(compare("BYTES", "YWJj"))
        self.assertFalse(compare("BYTES", "invalid!"))
        self.assertFalse(compare("BYTES", None))
        self.assertIsNone(cpp_string_bytes_comparison(
            "repeat", [("STRING", "abc"), ("INTEGER", 2)], expected,
            "STRING", "abcabc", False,
        ))
        self.assertIsNone(cpp_string_bytes_comparison(
            "repeat", args, ("BYTES", "abcabc"), "BYTES", "YWJjYWJj", False,
        ))

    def test_padding_aliases_remain_opt_in(self):
        args = [("BYTES", "a"), ("INTEGER", 2)]
        expected = ("STRING", "aa")
        self.assertIsNone(cpp_string_bytes_comparison(
            "lpad_bytes", args, expected, "BYTES", "YWE=", False,
        ))
        self.assertTrue(cpp_string_bytes_comparison(
            "lpad_bytes", args, expected, "BYTES", "YWE=", True,
        ))


if __name__ == "__main__":
    unittest.main()

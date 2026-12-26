import unittest

import check

SYMBOLS = {
    "pt_region": (0x1000, 0x1100),
    "pt_direct": (0x2000, 0x2100),
    "pt_indirect": (0x3000, 0x3100),
    "pt_recurse": (0x4000, 0x4100),
}
CALLS = {
    0x5000: ("direct", 0x5000 + 5),
    0x1010: ("direct", 0x1010 + 5),
    0x1020: ("indirect", 0x1020 + 5),
    0x1030: ("direct", 0x1030 + 5),
    0x4010: ("direct", 0x4010 + 5),
    **{addr: ("return", None) for addr in [0x1050, 0x2050, 0x3050, 0x4050]},
}
VALID = """call 5000 => 1000
call 1010 => 2000
return 2050 => 1015
call 1020 => 3000
return 3050 => 1025
call 1030 => 4000
call 4010 => 4000
call 4010 => 4000
call 4010 => 4000
return 4050 => 4015
return 4050 => 4015
return 4050 => 4015
return 4050 => 1035
return 1050 => 5005
"""


class ValidationTests(unittest.TestCase):
    def test_complete_sequence(self):
        result = check.validate(VALID, SYMBOLS, CALLS)
        self.assertEqual(
            (result["matched_events"], result["calls"], result["returns"]), (14, 7, 7)
        )
        self.assertEqual(result["call_instruction_kinds"], {"direct": 6, "indirect": 1})

    def test_unrelated_runtime_calls(self):
        check.validate(
            "tr strt 0 => 6000\nsyscall 6000 => 0\ncall 6000 => 7000\n"
            + VALID
            + "return 7001 => 6005\ntr end 6005 => 0\n",
            SYMBOLS,
            CALLS,
        )

    def test_every_single_missing_event(self):
        lines = VALID.splitlines()
        for i in range(len(lines)):
            with self.subTest(event=i), self.assertRaises(ValueError):
                check.validate("\n".join(lines[:i] + lines[i + 1 :]), SYMBOLS, CALLS)

    def test_empty_duplicate_and_reordered_events(self):
        for bad in (
            "",
            VALID + VALID,
            VALID.replace("call 1020 => 3000", "return 3050 => 1025"),
        ):
            with self.subTest(trace=bad), self.assertRaises(ValueError):
                check.validate(bad, SYMBOLS, CALLS)

    def test_loss_errors_and_unknown_format(self):
        for bad in (
            "PERF_RECORD_LOST 1",
            "AUXTRACE error: failed to decode",
            "call 1010 => garbage",
            "call 1010 2000",
            "tr strt 0 => 1000",
            "return (x) 2050 => 1015",
        ):
            with self.subTest(line=bad), self.assertRaises(ValueError):
                check.validate(VALID + bad, SYMBOLS, CALLS)

    def test_wrong_indirect_or_recursive_instruction(self):
        for address, wrong in ((0x1020, "direct"), (0x4010, "indirect")):
            with self.subTest(address=address), self.assertRaises(ValueError):
                check.validate(VALID, SYMBOLS, CALLS | {address: (wrong, address + 5)})

    def test_call_must_target_function_entry(self):
        with self.assertRaises(ValueError):
            check.validate(
                VALID.replace("call 1010 => 2000", "call 1010 => 2001"), SYMBOLS, CALLS
            )

    def test_missing_disassembly(self):
        with self.assertRaises(ValueError):
            check.validate(VALID, SYMBOLS, {})

    def test_wrong_return_within_caller_symbol(self):
        for row in ["return 2050 => 1016", "return 2051 => 1015"]:
            with self.subTest(row=row), self.assertRaises(ValueError):
                check.validate(
                    VALID.replace("return 2050 => 1015", row), SYMBOLS, CALLS
                )

    def test_trace_flags_are_scoped(self):
        check.validate(VALID + "  tr end  hw int   5005 => 5005\n", SYMBOLS, CALLS)
        invalid = VALID.replace(
            "return 2050", "tr end  hw int 6000 => 6000\nreturn 2050"
        )
        with self.assertRaises(ValueError):
            check.validate(invalid, SYMBOLS, CALLS)

    def test_disassembly_parser(self):
        self.assertEqual(
            check.read_sites(
                "  1010: call 2000 <pt_direct>\n  1020: callq *%rax\n  1030: jmp 4000\n"
            ),
            {0x1010: ("direct", 0x1020), 0x1020: ("indirect", 0x1030)},
        )

    def test_symbol_parser(self):
        text = "\n".join(
            f"{start:x} {end - start:x} T {name}"
            for name, (start, end) in SYMBOLS.items()
        )
        self.assertEqual(check.read_symbols(text), SYMBOLS)
        for bad in (
            "",
            text + "\n1000 100 T pt_region",
            text.replace("2000 100", "1000 100"),
        ):
            with self.subTest(symbols=bad), self.assertRaises(ValueError):
                check.read_symbols(bad)


if __name__ == "__main__":
    unittest.main()

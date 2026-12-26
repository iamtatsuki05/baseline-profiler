import unittest

from stamped import ROUNDS, TAG, parse_payloads, validate

SYMBOLS = {
    name: (i * 32, i * 32 + 32)
    for i, name in enumerate(
        ["pt_timed", "pt_region", "pt_direct", "pt_indirect", "pt_recurse"], 1
    )
}


def sample():
    # Each group has one wrapper and seven nested calls. Repeated nanoseconds
    # are legitimate clock readings and must not suppress any transition.
    events = [1, 2, 3, 0, 4, 0, 5, 5, 5, 5, 0, 0, 0, 0, 0, 0]
    pairs = []
    witnesses = []
    for k in range(ROUNDS):
        t = 100 + k * 100
        stamps = [t + 1] + [t + 5] * 14 + [t + 9]
        pairs.extend((TAG | number * 32, stamps[i]) for i, number in enumerate(events))
        witnesses.append(f"{t} {t + 2} {t + 8} {t + 10} 17")
    return pairs, "\n".join(witnesses)


class Markers(unittest.TestCase):
    def test_repeated_times_and_zero_return_id(self):
        pairs, witness = sample()
        text = "".join(f" IP: 0 payload: {x:#x}   \n" for pair in pairs for x in pair)
        self.assertEqual(
            validate(parse_payloads(text), SYMBOLS, witness)["named_transitions"], 1024
        )

    def test_incomplete_sequence(self):
        pairs, witness = sample()
        for i in range(16):
            with self.subTest(i=i), self.assertRaises(ValueError):
                validate(pairs[:i] + pairs[i + 1 :], SYMBOLS, witness)
        with self.assertRaises(ValueError):
            validate(pairs[:-16], SYMBOLS, witness)

    def test_reversed_time_or_bad_bracket(self):
        pairs, witness = sample()
        for i, time in [(1, 99), (0, 103), (15, 107), (15, 111)]:
            modified = pairs.copy()
            modified[i] = (pairs[i][0], time)
            with self.subTest(i=i, time=time), self.assertRaises(ValueError):
                validate(modified, SYMBOLS, witness)

    def test_ordered_child_transitions_outside_inner_witness(self):
        pairs, witness = sample()
        for skew in (101, 109):
            modified = pairs.copy()
            modified[1:15] = [(tag, skew) for tag, _ in modified[1:15]]
            with (
                self.subTest(skew=skew),
                self.assertRaisesRegex(ValueError, "child time"),
            ):
                validate(modified, SYMBOLS, witness)

    def test_wrong_site_or_word_order(self):
        pairs, witness = sample()
        for bad in [(32, 100), (TAG | 1234, 100), (TAG, 100), (101, TAG | 32)]:
            with self.subTest(marker=bad), self.assertRaises(ValueError):
                validate([bad, *pairs[1:]], SYMBOLS, witness)

    def test_decoder_incomplete_or_lost(self):
        for line in [
            "IP: 0 payload: 0x1",
            "lost events",
            "IP: 1 payload: 0x12",
            "IP: 0 payload: 0xfffffffffffffffff",
        ]:
            with self.subTest(line=line), self.assertRaises(ValueError):
                parse_payloads(line)


if __name__ == "__main__":
    unittest.main()

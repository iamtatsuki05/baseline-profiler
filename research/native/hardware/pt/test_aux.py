import struct
import unittest

from pt_records import check_records


def record(kind, body):
    return struct.pack("<IHH", kind, 0, 8 + len(body)) + body


def regular(records):
    return (
        struct.pack("<8sQQQQQQ", b"PERFILE2", 104, 144, 104, 0, 104, len(records))
        + bytes(48)
        + records
    )


def window(flags=0, n=15):
    return record(11, struct.pack("<QQQ", 0, n, flags))


def trace():
    return record(71, struct.pack("<Q", 16) + bytes(32)) + bytes(16)


class LossAudit(unittest.TestCase):
    def test_padding_copied_separately(self):
        data = regular(window() + trace() + record(3, bytes(16)))
        self.assertEqual(check_records(data), {"aux_bytes": 15, "copied_bytes": 16})

    def test_incomplete_buffers(self):
        for data in [
            b"",
            window(),
            trace(),
            window(n=17) + trace(),
            window() + trace()[:-1],
            window() + trace() + bytes(9),
        ]:
            with self.subTest(n=len(data)), self.assertRaises(ValueError):
                check_records(regular(data))

    def test_aux_flags(self):
        for flag in [1, 2, 4, 8, 256]:
            with (
                self.subTest(flag=flag),
                self.assertRaisesRegex(ValueError, "AUX flags"),
            ):
                check_records(regular(window(flag) + trace()))

    def test_loss_and_compression(self):
        for kind in [2, 5, 6, 13, 72, 81]:
            with (
                self.subTest(kind=kind),
                self.assertRaisesRegex(ValueError, "perf record indicates"),
            ):
                check_records(regular(window() + trace() + record(kind, bytes(16))))

    def test_truncated_file(self):
        data = regular(window() + trace())
        for length in range(len(data)):
            with self.subTest(length=length), self.assertRaises(ValueError):
                check_records(data[:length])


if __name__ == "__main__":
    unittest.main()

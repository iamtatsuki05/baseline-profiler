"""Check AUX loss in an uncompressed, little-endian perf v2 file from the fixed fixture."""

import struct

HEADER = struct.Struct("<8sQQQQQQ")
RECORD = struct.Struct("<IHH")
AUX = 11
AUXTRACE = 71
REJECT = {
    2: "lost",
    5: "throttle",
    6: "unthrottle",
    13: "lost samples",
    72: "AUXTRACE error",
    81: "compressed data",
}


def check_records(data):
    if len(data) < HEADER.size:
        raise ValueError("short perf file header")
    magic, header_size, _, _, _, pos, length = HEADER.unpack_from(data)
    end = pos + length
    if magic != b"PERFILE2" or not HEADER.size <= header_size <= pos or end > len(data):
        raise ValueError("invalid perf data section")
    aux = payload = 0
    while pos < end:
        if pos + RECORD.size > end:
            raise ValueError("short perf record")
        kind, _, size = RECORD.unpack_from(data, pos)
        if size < RECORD.size or pos + size > end:
            raise ValueError("invalid perf record size")
        if kind in REJECT:
            raise ValueError("perf record indicates " + REJECT[kind])
        if kind == AUX:
            if size < 32:
                raise ValueError("short AUX record")
            _, count, flags = struct.unpack_from("<QQQ", data, pos + RECORD.size)
            if flags:
                raise ValueError(f"unexpected AUX flags {flags:#x}")
            aux += count
        if kind == AUXTRACE:
            if size < 48:
                raise ValueError("short AUXTRACE record")
            count = struct.unpack_from("<Q", data, pos + RECORD.size)[0]
            # An AUXTRACE record's bytes follow its header outside header.size.
            if pos + size + count > end:
                raise ValueError("truncated AUXTRACE payload")
            payload += count
            pos += count
        pos += size
    if not 0 < aux <= payload:
        raise ValueError("missing or incomplete AUX data")
    return {"aux_bytes": aux, "copied_bytes": payload}

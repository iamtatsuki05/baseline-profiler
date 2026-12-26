// libipt 2.x has a C API. No perf events or device access are needed here.
#include <intel-pt.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static void check(int ok) {
    if (!ok) {
        fputs("invalid PTWRITE control stream\n", stderr);
        exit(EXIT_FAILURE);
    }
}

int main(void) {
    // Bounded to the small single-thread fixture, never an unbounded perf dump.
    uint64_t words[4096];
    uint8_t packets[65536];
    const size_t size = fread(words, 1, sizeof(words), stdin);
    check(feof(stdin) && !ferror(stdin) && size && size % 16 == 0);
    struct pt_config config;
    pt_config_init(&config);
    config.begin = packets;
    config.end = packets + sizeof(packets);
    struct pt_encoder *encoder = pt_alloc_encoder(&config);
    check(encoder != NULL);
    struct pt_packet p = {.type = ppt_psb};
    check(pt_enc_next(encoder, &p) > 0);
    p.type = ppt_psbend;
    check(pt_enc_next(encoder, &p) > 0);
    p.type = ppt_ptw;
    p.payload.ptw.plc = 1;
    p.payload.ptw.ip = 0;
    for (size_t i = 0; i < size / sizeof(uint64_t); ++i) {
        p.payload.ptw.payload = words[i];
        check(pt_enc_next(encoder, &p) > 0);
    }
    uint64_t length;
    check(pt_enc_get_offset(encoder, &length) == 0);
    pt_free_encoder(encoder);
    config.end = packets + length;
    struct pt_packet_decoder *decoder = pt_pkt_alloc_decoder(&config);
    check(decoder != NULL);
    check(pt_pkt_sync_forward(decoder) >= 0);
    check(pt_pkt_next(decoder, &p, sizeof(p)) > 0 && p.type == ppt_psb);
    check(pt_pkt_next(decoder, &p, sizeof(p)) > 0 && p.type == ppt_psbend);
    for (size_t i = 0; i < size / sizeof(uint64_t); ++i) {
        check(pt_pkt_next(decoder, &p, sizeof(p)) > 0);
        check(p.type == ppt_ptw && p.payload.ptw.plc == 1 && !p.payload.ptw.ip);
        check(fwrite(&p.payload.ptw.payload, sizeof(uint64_t), 1, stdout) == 1);
    }
    check(pt_pkt_next(decoder, &p, sizeof(p)) == -pte_eos);
    pt_pkt_free_decoder(decoder);
    return fflush(stdout) == 0 ? EXIT_SUCCESS : EXIT_FAILURE;
}

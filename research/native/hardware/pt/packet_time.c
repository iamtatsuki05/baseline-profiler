// Offline libipt experiment. These bytes are decoder input and never execute.
#include <intel-pt.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

enum { base = 0x1000 };
static const uint8_t image[] = {
    0xe8, 11, 0, 0, 0, 0xe8, 6, 0, 0, 0, 0xff, 0xe0, // call outer twice, jump out
    0x90, 0x90, 0x90, 0x90,
    0xe8, 3, 0, 0, 0, 0xc3, // outer calls leaf, then returns
    0x90, 0x90, 0x90, 0xc3  // leaf starts at the last nop
};

static int read_image(uint8_t *out, size_t n, const struct pt_asid *asid,
                      uint64_t ip, void *context) {
    (void)asid;
    (void)context;
    if (ip < base || ip - base >= sizeof(image))
        return -pte_nomap;
    size_t left = sizeof(image) - (size_t)(ip - base);
    if (n > left)
        n = left;
    memcpy(out, image + (ip - base), n);
    return (int)n;
}

static void require(int ok, const char *reason) {
    if (!ok) {
        fprintf(stderr, "%s\n", reason);
        exit(EXIT_FAILURE);
    }
}

static int checked(int code) {
    if (code < 0) {
        fprintf(stderr, "libipt: %s\n", pt_errstr(pt_errcode(code)));
        exit(EXIT_FAILURE);
    }
    return code;
}

static void emit(struct pt_encoder *encoder, enum pt_packet_type type, uint64_t value) {
    struct pt_packet p = {.type = type};
    switch (type) {
    case ppt_psb:
    case ppt_psbend:
        break;
    case ppt_cbr:
        p.payload.cbr.ratio = (uint8_t)value;
        break;
    case ppt_cyc:
        p.payload.cyc.value = value;
        break;
    case ppt_tsc:
        p.payload.tsc.tsc = value;
        break;
    case ppt_mode:
        p.payload.mode.leaf = pt_mol_exec;
        p.payload.mode.bits.exec = pt_set_exec_mode(ptem_64bit);
        break;
    case ppt_tnt_8:
        p.payload.tnt.bit_size = 4;
        p.payload.tnt.payload = value;
        break;
    case ppt_fup:
    case ppt_tip:
    case ppt_tip_pgd:
        p.payload.ip.ipc = pt_ipc_full;
        p.payload.ip.ip = value;
        break;
    default:
        require(0, "unexpected test packet");
    }
    checked(pt_enc_next(encoder, &p));
}

static void encode(struct pt_config *config, int compressed, int cycles) {
    struct pt_encoder *encoder = pt_alloc_encoder(config);
    require(encoder != NULL, "encoder allocation failed");
    emit(encoder, ppt_psb, 0);
    emit(encoder, ppt_tsc, 100000);
    if (cycles)
        emit(encoder, ppt_cbr, config->nom_freq);
    emit(encoder, ppt_mode, 0);
    emit(encoder, ppt_fup, base);
    emit(encoder, ppt_psbend, 0);
    if (compressed) {
        if (cycles)
            emit(encoder, ppt_cyc, 40);
        emit(encoder, ppt_tnt_8, 0xf);
    } else {
        const unsigned targets[] = {21, 5, 21, 10};
        for (size_t i = 0; i < 4; ++i) {
            if (cycles)
                emit(encoder, ppt_cyc, 10);
            emit(encoder, ppt_tip, base + targets[i]);
        }
    }
    if (cycles)
        emit(encoder, ppt_cyc, 10);
    emit(encoder, ppt_tip_pgd, base + 64);
    uint64_t bytes;
    checked(pt_enc_get_offset(encoder, &bytes));
    pt_free_encoder(encoder);
    config->end = config->begin + bytes;
}

static void decode(struct pt_config *config, int compressed, int cycles) {
    const unsigned offsets[] = {0, 16, 24, 25, 21, 5, 16, 24, 25, 21, 10};
    const enum pt_insn_class classes[] = {
        ptic_call, ptic_call, ptic_other, ptic_return, ptic_return,
        ptic_call, ptic_call, ptic_other, ptic_return, ptic_return, ptic_jump
    };
    struct pt_insn_decoder *decoder = pt_insn_alloc_decoder(config);
    require(decoder != NULL, "decoder allocation failed");
    checked(pt_image_set_callback(pt_insn_get_image(decoder), read_image, NULL));
    int status = checked(pt_insn_sync_forward(decoder));
    int stopped = 0;
    size_t n = 0, edges = 0;
    uint64_t times[8];
    for (;;) {
        while (status & pts_event_pending) {
            struct pt_event event;
            status = checked(pt_insn_event(decoder, &event, sizeof(event)));
            require(event.type == ptev_exec_mode || event.type == ptev_disabled ||
                    (cycles && event.type == ptev_cbr), "unexpected decoder event");
            stopped += event.type == ptev_disabled;
        }
        struct pt_insn insn;
        status = pt_insn_next(decoder, &insn, sizeof(insn));
        if (status == -pte_eos)
            break;
        checked(status);
        require(n < sizeof(offsets) / sizeof(offsets[0]) &&
                insn.ip == base + offsets[n] && insn.iclass == classes[n],
                "instruction path changed");
        ++n;
        uint64_t time;
        uint32_t lost_mtc, lost_cyc;
        checked(pt_insn_time(decoder, &time, &lost_mtc, &lost_cyc));
        require(!lost_mtc && !lost_cyc, "dropped clock packet");
        if (insn.iclass == ptic_call || insn.iclass == ptic_return)
            times[edges++] = time;
    }
    pt_insn_free_decoder(decoder);
    require(n == 11 && edges == 8 && stopped == 1, "incomplete path");
    for (size_t i = 0; i < edges; ++i) {
        printf("%s,%d,%td,%zu,%s,%" PRIu64 "\n", compressed ? "tnt" : "tip",
               cycles, config->end - config->begin, i, (i % 4 < 2) ? "call" : "return", times[i]);
    }
}

int main(void) {
    puts("returns,cyc,packet_bytes,ordinal,edge,decoder_ticks");
    for (int cycles = 0; cycles <= 1; ++cycles) {
        for (int compressed = 0; compressed <= 1; ++compressed) {
            uint8_t bytes[256];
            struct pt_config config;
            pt_config_init(&config);
            config.begin = bytes;
            config.end = bytes + sizeof(bytes);
            config.nom_freq = 30;
            encode(&config, compressed, cycles);
            decode(&config, compressed, cycles);
        }
    }
    return 0;
}

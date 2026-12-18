#include <stdint.h>
#include <stdlib.h>
#include "md4c.h"

// Match probe.rs. Consume every native callback, including inline boundaries.
// The untimed audit also folds text and tags into a common projection.
typedef struct {
    uint64_t events, inlines, text_bytes, digest, audit;
} Stats;

static void mix(Stats *s, uint64_t word) {
    s->digest = (s->digest ^ word) * UINT64_C(1099511628211);
}

static void bytes(Stats *s, const char *p, MD_SIZE n) {
    for (MD_SIZE i = 0; i < n; ++i) mix(s, (unsigned char)p[i]);
}

static void attribute(Stats *s, MD_ATTRIBUTE value) {
    bytes(s, value.text, value.size);
    mix(s, '|'+256);
}

static int open_block(MD_BLOCKTYPE type, void *detail, void *user) {
    Stats *s = user;
    ++s->events;
    if (!s->audit) return 0;
    switch (type) {
        case MD_BLOCK_DOC: case MD_BLOCK_THEAD: case MD_BLOCK_TBODY: break;
        case MD_BLOCK_QUOTE: mix(s, '>'+256); break;
        case MD_BLOCK_UL: mix(s, '-'+256); break;
        case MD_BLOCK_OL: mix(s, '1'+256); mix(s, ((MD_BLOCK_OL_DETAIL *)detail)->start); break;
        case MD_BLOCK_LI: {
            MD_BLOCK_LI_DETAIL *li = detail;
            mix(s, '+'+256);
            if (li->is_task) mix(s, (li->task_mark == ' ' ? '0' : 'x') + 256);
            break;
        }
        case MD_BLOCK_HR: mix(s, 'R'+256); break;
        case MD_BLOCK_H: mix(s, '#'+256); mix(s, ((MD_BLOCK_H_DETAIL *)detail)->level); break;
        case MD_BLOCK_CODE: {
            MD_BLOCK_CODE_DETAIL *code = detail;
            mix(s, (code->fence_char ? 'F' : 'I') + 256);
            if (code->fence_char) attribute(s, code->info);
            break;
        }
        case MD_BLOCK_P: mix(s, 'P'+256); break;
        case MD_BLOCK_TABLE: mix(s, 'T'+256); break;
        case MD_BLOCK_TR: mix(s, 'r'+256); break;
        case MD_BLOCK_TH: case MD_BLOCK_TD: mix(s, 'c'+256); break;
        default: return 1;
    }
    return 0;
}

static int close_block(MD_BLOCKTYPE type, void *detail, void *user) {
    Stats *s = user;
    ++s->events;
    if (s->audit && type != MD_BLOCK_DOC && type != MD_BLOCK_THEAD &&
        type != MD_BLOCK_TBODY && type != MD_BLOCK_HR) mix(s, '/'+256);
    return 0;
}

static int open_span(MD_SPANTYPE type, void *detail, void *user) {
    Stats *s = user;
    ++s->events;
    ++s->inlines;
    if (!s->audit) return 0;
    switch (type) {
        case MD_SPAN_EM: mix(s, 'e'+256); break;
        case MD_SPAN_STRONG: mix(s, 's'+256); break;
        case MD_SPAN_CODE: mix(s, 'k'+256); break;
        case MD_SPAN_DEL: mix(s, '~'+256); break;
        case MD_SPAN_A: {
            MD_SPAN_A_DETAIL *link = detail;
            mix(s, 'a'+256);
            attribute(s, link->href);
            attribute(s, link->title);
            break;
        }
        case MD_SPAN_IMG: {
            MD_SPAN_IMG_DETAIL *image = detail;
            mix(s, 'i'+256);
            attribute(s, image->src);
            attribute(s, image->title);
            break;
        }
        default: return 1;
    }
    return 0;
}

static int close_span(MD_SPANTYPE type, void *detail, void *user) {
    Stats *s = user;
    ++s->events;
    if (s->audit) mix(s, '/'+256);
    return 0;
}

static int text(MD_TEXTTYPE type, const MD_CHAR *value, MD_SIZE n, void *user) {
    Stats *s = user;
    ++s->events;
    if (type != MD_TEXT_SOFTBR && type != MD_TEXT_BR) s->text_bytes += n;
    if (s->audit) {
        if (type == MD_TEXT_SOFTBR) mix(s, 'b'+256);
        else if (type == MD_TEXT_BR) mix(s, 'B'+256);
        else bytes(s, value, n);
    }
    return 0;
}

int consume_md4c(const char *src, uint32_t n, Stats *out) {
    static const MD_PARSER parser = {
        .flags = MD_FLAG_NOHTMLSPANS | MD_FLAG_NOHTMLBLOCKS | MD_FLAG_TABLES |
            MD_FLAG_TASKLISTS | MD_FLAG_STRIKETHROUGH | MD_FLAG_PERMISSIVEURLAUTOLINKS |
            MD_FLAG_PERMISSIVEEMAILAUTOLINKS | MD_FLAG_PERMISSIVEWWWAUTOLINKS,
        .enter_block = open_block, .leave_block = close_block,
        .enter_span = open_span, .leave_span = close_span, .text = text
    };
    return md_parse(src, n, &parser, out);
}

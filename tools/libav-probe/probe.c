// Local benchmark only. The runner supplies generated MP4 and Matroska clips.
// One process handles its arguments in order with fresh state for each file.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/common.h>
#include <libavutil/frame.h>
#include <libavutil/mastering_display_metadata.h>
#include <libavutil/pixdesc.h>

static void check(int result) {
    if (result < 0) {
        fprintf(stderr, "libav failed: %s\n", av_err2str(result));
        exit(1);
    }
}

static void require(int condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "%s\n", message);
        exit(1);
    }
}

// Drain each packet before sending the next, including delayed B-frames
// when the twelfth video packet has been sent.
static void decode(AVCodecContext *decoder, AVPacket *packet, AVFrame *frame, int *count) {
    check(avcodec_send_packet(decoder, packet));
    for (;;) {
        int result = avcodec_receive_frame(decoder, frame);
        if (result == AVERROR_EOF || result == AVERROR(EAGAIN))
            break;
        check(result);
        const AVFrameSideData *display = av_frame_get_side_data(frame, AV_FRAME_DATA_MASTERING_DISPLAY_METADATA);
        const AVFrameSideData *light = av_frame_get_side_data(frame, AV_FRAME_DATA_CONTENT_LIGHT_LEVEL);
        const AVMasteringDisplayMetadata *master = display ? (const AVMasteringDisplayMetadata *)display->data : NULL;
        int64_t peak = master && master->has_luminance ? av_rescale(1, master->max_luminance.num,
                                                                   master->max_luminance.den) : 0;
        unsigned max_cll = light ? ((const AVContentLightMetadata *)light->data)->MaxCLL : 0;
        printf("%s[%d,%d,%" PRId64 ",%u]", *count ? "," : "", !!(frame->flags & AV_FRAME_FLAG_KEY),
               av_frame_get_side_data(frame, AV_FRAME_DATA_A53_CC) != NULL, peak, max_cll);
        ++*count;
        av_frame_unref(frame);
    }
}

static int64_t ms(int64_t ticks, AVRational time_base) {
    return av_rescale_q(ticks, time_base, (AVRational){1, 1000});
}

enum { MAX_STREAMS = 4 };

static const char *name(const char *value) {
    require(value != NULL, "Missing pixel format or color information");
    return value;
}

static void streams(const AVFormatContext *input) {
    printf("{\"streams\":[");
    for (unsigned i = 0; i < input->nb_streams; ++i) {
        const AVStream *stream = input->streams[i];
        const AVCodecParameters *p = stream->codecpar;
        const AVDictionaryEntry *tag = av_dict_get(stream->metadata, "language", NULL, 0);
        const char *lang = tag ? tag->value : "";
        require(!lang[strspn(lang, "abcdefghijklmnopqrstuvwxyz")], "Unexpected language");
        printf("%s[\"%s\",\"%s\",%d,%d", i ? "," : "", avcodec_get_name(p->codec_id), lang,
               !!(stream->disposition & AV_DISPOSITION_DEFAULT), !!(stream->disposition & AV_DISPOSITION_FORCED));
        if (p->codec_type == AVMEDIA_TYPE_VIDEO) {
            printf(",%d,%d,\"%s\",\"%s\",\"%s\",\"%s\"", p->width, p->height, name(av_get_pix_fmt_name(p->format)),
                   name(av_color_primaries_name(p->color_primaries)), name(av_color_transfer_name(p->color_trc)),
                   name(av_color_space_name(p->color_space)));
        } else if (p->codec_type == AVMEDIA_TYPE_AUDIO) {
            printf(",%d,%d", p->ch_layout.nb_channels, p->sample_rate);
        }
        printf("]");
    }
    printf("],\"duration\":%" PRId64, ms(input->duration, AV_TIME_BASE_Q));
}

static void probe(const char *file) {
    require(!strncmp(file, "file:", 5), "Expected a local file");
    AVFormatContext *input = NULL;
    AVDictionary *options = NULL;
    check(av_dict_set(&options, "protocol_whitelist", "file", 0));
    check(av_dict_set(&options, "format_whitelist", "mov,matroska", 0));
    int opened = avformat_open_input(&input, file, NULL, &options);
    av_dict_free(&options);
    if (opened == AVERROR_INVALIDDATA) {
        puts("null");
        return;
    }
    check(opened);
    check(avformat_find_stream_info(input, NULL));
    require(input->nb_streams >= 2 && input->nb_streams <= MAX_STREAMS &&
            input->start_time == 0 && input->duration > AV_TIME_BASE, "Unexpected stream count or timing");
    const AVCodecParameters *v = input->streams[0]->codecpar;
    require(v->codec_id == AV_CODEC_ID_H264 || v->codec_id == AV_CODEC_ID_HEVC, "Expected H.264 or HEVC");
    const AVCodec *codec = avcodec_find_decoder(v->codec_id);
    require(codec != NULL, "Missing video decoder");
    AVCodecContext *decoder = avcodec_alloc_context3(codec);
    AVPacket *pkt = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    require(decoder && pkt && frame, "Allocation failed");
    check(avcodec_parameters_to_context(decoder, v));
    decoder->thread_count = 1;
    check(avcodec_open2(decoder, codec, NULL));

    streams(input);
    int frames = 0, video_packets = 0;
    struct {
        int stream;
        int64_t pts, dts;
    } packets[128];
    printf(",\"frames\":[");
    // Only MP4 needs timestamps to check decode order. For Matroska
    // stop as soon as the frame sample is complete.
    size_t count = input->iformat == av_find_input_format("mov") ? FF_ARRAY_ELEMS(packets) : 0;
    for (size_t i = 0; i < count || video_packets < 12; ++i) {
        check(av_read_frame(input, pkt));
        if (i < count) {
            packets[i].stream = pkt->stream_index;
            packets[i].pts = pkt->pts;
            packets[i].dts = pkt->dts;
        }
        if (pkt->stream_index == 0 && video_packets < 12) {
            decode(decoder, pkt, frame, &frames);
            ++video_packets;
        }
        av_packet_unref(pkt);
    }
    decode(decoder, NULL, frame, &frames);
    avcodec_free_context(&decoder);
    av_frame_free(&frame);
    printf("],\"packets\":[");
    for (size_t i = 0; i < count; ++i)
        printf("%s[%d,%" PRId64 ",%" PRId64 "]", i ? "," : "",
               packets[i].stream, packets[i].pts, packets[i].dts);

    // Read packets from the preceding keyframe. No need to decode the tail.
    int64_t target = input->duration - AV_TIME_BASE;
    check(avformat_seek_file(input, -1, INT64_MIN, target, INT64_MAX, 0));
    int64_t ends[MAX_STREAMS] = {0};
    for (;;) {
        int result = av_read_frame(input, pkt);
        if (result == AVERROR_EOF)
            break;
        check(result);
        int i = pkt->stream_index;
        require((unsigned)i < input->nb_streams && i < MAX_STREAMS && pkt->pts != AV_NOPTS_VALUE, "Unexpected packet");
        AVRational tb = input->streams[i]->time_base;
        int64_t end = av_sat_add64(ms(pkt->pts, tb), ms(pkt->duration, tb));
        if (end > ends[i])
            ends[i] = end;
        av_packet_unref(pkt);
    }
    printf("],\"ends\":[");
    for (unsigned i = 0; i < input->nb_streams; ++i) {
        if (input->streams[i]->codecpar->codec_type == AVMEDIA_TYPE_SUBTITLE)
            continue;
        require(ends[i] > 0, "Missing track end");
        printf("%s%" PRId64, i ? "," : "", ends[i]);
    }
    puts("]}");
    av_packet_free(&pkt);
    avformat_close_input(&input);
}

int main(int argc, char **argv) {
    require(argc > 1, "Expected generated clips");
    av_log_set_level(AV_LOG_ERROR);
    for (int i = 1; i < argc; ++i)
        probe(argv[i]);
    return 0;
}

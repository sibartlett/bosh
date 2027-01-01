// Local benchmark only. The runner supplies generated H.264 + AAC MP4s.
// One process handles its arguments in order with fresh state for each file.
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/common.h>
#include <libavutil/frame.h>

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
        printf("%s[%d,%d]", *count ? "," : "", !!(frame->flags & AV_FRAME_FLAG_KEY),
               av_frame_get_side_data(frame, AV_FRAME_DATA_A53_CC) != NULL);
        ++*count;
        av_frame_unref(frame);
    }
}

static int64_t ms(int64_t ticks, AVRational time_base) {
    return av_rescale_q(ticks, time_base, (AVRational){1, 1000});
}

static void probe(const char *file) {
    require(!strncmp(file, "file:", 5), "Expected a local file");
    const AVInputFormat *mov = av_find_input_format("mov");
    require(mov != NULL, "Missing MP4 demuxer");
    AVFormatContext *input = NULL;
    AVDictionary *options = NULL;
    check(av_dict_set(&options, "protocol_whitelist", "file", 0));
    check(avformat_open_input(&input, file, mov, &options));
    av_dict_free(&options);
    check(avformat_find_stream_info(input, NULL));
    require(input->nb_streams == 2 && input->start_time == 0 && input->duration > AV_TIME_BASE,
            "Expected two streams starting at zero");
    const AVCodecParameters *v = input->streams[0]->codecpar;
    const AVCodecParameters *a = input->streams[1]->codecpar;
    require(v->codec_id == AV_CODEC_ID_H264 && a->codec_id == AV_CODEC_ID_AAC, "Expected H.264 then AAC");
    const AVCodec *codec = avcodec_find_decoder(v->codec_id);
    require(codec != NULL, "Missing H.264 decoder");
    AVCodecContext *decoder = avcodec_alloc_context3(codec);
    AVPacket *pkt = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    require(decoder && pkt && frame, "Allocation failed");
    check(avcodec_parameters_to_context(decoder, v));
    decoder->thread_count = 1;
    check(avcodec_open2(decoder, codec, NULL));

    printf("{\"video\":[\"%s\",%d,%d],\"audio\":[\"%s\",%d,%d],\"duration\":%" PRId64,
           avcodec_get_name(v->codec_id), v->width, v->height, avcodec_get_name(a->codec_id),
           a->ch_layout.nb_channels, a->sample_rate, ms(input->duration, AV_TIME_BASE_Q));
    int frames = 0, video_packets = 0;
    struct {
        int stream;
        int64_t pts, dts;
    } packets[128];
    printf(",\"frames\":[");
    for (size_t i = 0; i < FF_ARRAY_ELEMS(packets); ++i) {
        check(av_read_frame(input, pkt));
        packets[i].stream = pkt->stream_index;
        packets[i].pts = pkt->pts;
        packets[i].dts = pkt->dts;
        if (pkt->stream_index == 0 && video_packets < 12) {
            decode(decoder, pkt, frame, &frames);
            ++video_packets;
        }
        av_packet_unref(pkt);
    }
    require(video_packets == 12, "Too few video packets");
    decode(decoder, NULL, frame, &frames);
    avcodec_free_context(&decoder);
    av_frame_free(&frame);
    printf("],\"packets\":[");
    for (size_t i = 0; i < FF_ARRAY_ELEMS(packets); ++i)
        printf("%s[%d,%" PRId64 ",%" PRId64 "]", i ? "," : "",
               packets[i].stream, packets[i].pts, packets[i].dts);

    // Read packets from the preceding keyframe. No need to decode the tail.
    int64_t target = input->duration - AV_TIME_BASE;
    check(avformat_seek_file(input, -1, INT64_MIN, target, INT64_MAX, 0));
    int64_t ends[2] = {0, 0};
    for (;;) {
        int result = av_read_frame(input, pkt);
        if (result == AVERROR_EOF)
            break;
        check(result);
        int i = pkt->stream_index;
        require(i >= 0 && i < 2 && pkt->pts != AV_NOPTS_VALUE, "Unexpected packet");
        AVRational tb = input->streams[i]->time_base;
        int64_t end = av_sat_add64(ms(pkt->pts, tb), ms(pkt->duration, tb));
        if (end > ends[i])
            ends[i] = end;
        av_packet_unref(pkt);
    }
    require(ends[0] && ends[1], "Missing track end");
    printf("],\"ends\":[%" PRId64 ",%" PRId64 "]}\n", ends[0], ends[1]);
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

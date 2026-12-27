/* The sound half of the fake Soloist: plays the test signal into a PipeWire
 * node, driven by one-line commands on standard input.
 *
 *   play TRACK INDEX | pause | resume | stop      (end of input: quit)
 *
 * Prints "T <track>" when a track ends and the next one starts, without a gap,
 * and "P <frame>" about every 100 ms: how far it has played.
 *
 * Like the real Soloist, it fills its buffers on its main loop, which makes the
 * node asynchronous for PipeWire (node.async = true). FAKE_REALTIME=1 fills
 * them inside the cycle instead.
 *
 * Usage: fake_sound NODE TRACK_FRAMES */
#include "signal.h"
#include <pipewire/pipewire.h>
#include <pthread.h>
#include <spa/param/audio/format-utils.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static struct pw_main_loop *loop;
static struct pw_stream *stream;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static uint32_t track = 1;
static uint64_t at, length;
static int playing;

static void on_process(void *data) {
    struct pw_buffer *b = pw_stream_dequeue_buffer(stream);
    if (!b) return;
    struct spa_data *d = &b->buffer->datas[0];
    uint32_t n = d->maxsize / 8;
    if (b->requested && b->requested < n) n = b->requested;
    float *out = d->data;
    int changed = 0;
    static uint32_t since_report;
    uint64_t now;
    pthread_mutex_lock(&lock);
    for (uint32_t i = 0; i < n; i++, out += 2) {
        if (!playing) {
            out[0] = out[1] = 0;
            continue;
        }
        signal_frame(track, at++, out);
        if (at >= length) {
            at = 0;
            track++;
            changed = track;
        }
    }
    now = at;
    pthread_mutex_unlock(&lock);
    d->chunk->offset = 0;
    d->chunk->stride = 8;
    d->chunk->size = n * 8;
    pw_stream_queue_buffer(stream, b);
    if (changed) printf("T %d\n", changed);
    since_report += n;
    if (changed || since_report >= 4410) {
        since_report = 0;
        printf("P %llu\n", (unsigned long long)now);
        fflush(stdout);
    }
}

static void on_state(void *data, enum pw_stream_state old, enum pw_stream_state new,
                     const char *error) {
    fprintf(stderr, "fake_sound: %s -> %s %s\n", pw_stream_state_as_string(old),
            pw_stream_state_as_string(new), error ? error : "");
}

static const struct pw_stream_events events = {
    PW_VERSION_STREAM_EVENTS,
    .process = on_process,
    .state_changed = on_state,
};

static int set_active(struct spa_loop *l, bool async, uint32_t seq, const void *d, size_t s,
                      void *u) {
    pw_stream_set_active(stream, *(const bool *)d);
    return 0;
}

static int quit(struct spa_loop *l, bool async, uint32_t seq, const void *d, size_t s, void *u) {
    pw_main_loop_quit(loop);
    return 0;
}

static void *commands(void *unused) {
    char line[128], word[16];
    struct pw_loop *l = pw_main_loop_get_loop(loop);
    while (fgets(line, sizeof line, stdin)) {
        unsigned t = 0;
        unsigned long long i = 0;
        if (sscanf(line, "%15s %u %llu", word, &t, &i) < 1) continue;
        bool active = !strcmp(word, "play") || !strcmp(word, "resume");
        pthread_mutex_lock(&lock);
        if (!strcmp(word, "play")) {
            track = t;
            at = i;
        }
        playing = active;
        pthread_mutex_unlock(&lock);
        pw_loop_invoke(l, set_active, 0, &active, sizeof active, false, NULL);
    }
    pw_loop_invoke(l, quit, 0, NULL, 0, false, NULL);
    return NULL;
}

int main(int argc, char **argv) {
    if (argc != 3) return 2;
    length = strtoull(argv[2], NULL, 10);
    pw_init(&argc, &argv);
    loop = pw_main_loop_new(NULL);
    stream = pw_stream_new_simple(
        pw_main_loop_get_loop(loop), "fake-soloist",
        pw_properties_new(PW_KEY_MEDIA_TYPE, "Audio", PW_KEY_MEDIA_CATEGORY, "Playback",
                          PW_KEY_MEDIA_ROLE, "Music", PW_KEY_TARGET_OBJECT, argv[1],
                          PW_KEY_NODE_NAME, "fake-soloist", PW_KEY_NODE_LATENCY, "1024/44100",
                          "node.dont-fallback", "true", NULL),
        &events, NULL);
    uint8_t buffer[1024];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(buffer, sizeof buffer);
    const struct spa_pod *params[1] = {spa_format_audio_raw_build(
        &b, SPA_PARAM_EnumFormat,
        &SPA_AUDIO_INFO_RAW_INIT(.format = SPA_AUDIO_FORMAT_F32, .channels = 2, .rate = 44100,
                                 .position = {SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR}))};
    pw_stream_connect(stream, PW_DIRECTION_OUTPUT, PW_ID_ANY,
                      PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_INACTIVE |
                          PW_STREAM_FLAG_MAP_BUFFERS |
                          (getenv("FAKE_REALTIME") ? PW_STREAM_FLAG_RT_PROCESS : 0),
                      params, 1);
    pthread_t reader;
    pthread_create(&reader, NULL, commands, NULL);
    pw_main_loop_run(loop);
    return 0;
}

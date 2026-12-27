/* An ALSA sound card that exists only in memory, for testing without hardware.
 *
 * It behaves like a real one: it consumes frames at its own clock, underruns
 * when it is not fed, and refuses to be opened twice. Everything it plays goes
 * to RECORD (raw frames), and what happens to it to RECORD.log, as
 * "<monotonic seconds> <event> <frames played so far>".
 *
 * asoundrc: pcm.card { type testcard record "/path" ppm 0 pause 1 } */
#include <alsa/asoundlib.h>
#include <alsa/pcm_external.h>
#include <pthread.h>
#include <stdbool.h>
#include <sys/file.h>
#include <sys/timerfd.h>
#include <time.h>

typedef struct {
    snd_pcm_ioplug_t io;
    pthread_mutex_t lock;
    pthread_t clock;
    int record, busy, timer;
    FILE *log;
    double rate_factor;
    char *ring;
    size_t frame;
    uint64_t played, written; /* since prepare */
    uint64_t total;           /* since the file was opened */
    bool running, paused, xrun, closing;
    double since;    /* when the clock last (re)started */
    uint64_t base;   /* `played` at that time */
} card_t;

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void event(card_t *c, const char *what) {
    fprintf(c->log, "%.6f %s %llu\n", now(), what, (unsigned long long)c->total);
    fflush(c->log);
}

/* Plays what is due. Called with the lock held. */
static void advance(card_t *c) {
    if (!c->running || c->paused) return;
    uint64_t due = c->base + (uint64_t)((now() - c->since) * c->io.rate * c->rate_factor);
    bool dry = due > c->written;
    if (dry) due = c->written;
    while (c->played < due) {
        size_t from = c->played % c->io.buffer_size;
        size_t n = c->io.buffer_size - from;
        if (n > due - c->played) n = due - c->played;
        if (write(c->record, c->ring + from * c->frame, n * c->frame) < 0) event(c, "record-error");
        c->played += n;
        c->total += n;
    }
    if (dry) {
        c->running = false;
        c->xrun = true;
        event(c, "xrun");
    }
}

static void *clock_thread(void *p) {
    card_t *c = p;
    struct timespec ms = {0, 1000000};
    while (!c->closing) {
        pthread_mutex_lock(&c->lock);
        advance(c);
        pthread_mutex_unlock(&c->lock);
        nanosleep(&ms, NULL);
    }
    return NULL;
}

static int card_start(snd_pcm_ioplug_t *io) {
    card_t *c = io->private_data;
    pthread_mutex_lock(&c->lock);
    c->running = true;
    c->paused = false;
    c->since = now();
    c->base = c->played;
    event(c, "start");
    pthread_mutex_unlock(&c->lock);
    return 0;
}

static int card_stop(snd_pcm_ioplug_t *io) {
    card_t *c = io->private_data;
    pthread_mutex_lock(&c->lock);
    advance(c);
    if (c->running) event(c, "stop");
    c->running = c->paused = false;
    pthread_mutex_unlock(&c->lock);
    return 0;
}

static int card_pause(snd_pcm_ioplug_t *io, int on) {
    card_t *c = io->private_data;
    pthread_mutex_lock(&c->lock);
    advance(c);
    c->paused = on;
    c->since = now();
    c->base = c->played;
    event(c, on ? "pause" : "resume");
    pthread_mutex_unlock(&c->lock);
    return 0;
}

static snd_pcm_sframes_t card_pointer(snd_pcm_ioplug_t *io) {
    card_t *c = io->private_data;
    pthread_mutex_lock(&c->lock);
    advance(c);
    snd_pcm_sframes_t r = c->xrun ? -EPIPE : (snd_pcm_sframes_t)(c->played % io->buffer_size);
    pthread_mutex_unlock(&c->lock);
    return r;
}

static snd_pcm_sframes_t card_transfer(snd_pcm_ioplug_t *io, const snd_pcm_channel_area_t *areas,
                                       snd_pcm_uframes_t offset, snd_pcm_uframes_t size) {
    card_t *c = io->private_data;
    const char *src = (const char *)areas[0].addr + (areas[0].first + areas[0].step * offset) / 8;
    pthread_mutex_lock(&c->lock);
    for (snd_pcm_uframes_t done = 0; done < size;) {
        size_t to = c->written % io->buffer_size;
        size_t n = io->buffer_size - to;
        if (n > size - done) n = size - done;
        memcpy(c->ring + to * c->frame, src + done * c->frame, n * c->frame);
        c->written += n;
        done += n;
    }
    pthread_mutex_unlock(&c->lock);
    return size;
}

static int card_prepare(snd_pcm_ioplug_t *io) {
    card_t *c = io->private_data;
    pthread_mutex_lock(&c->lock);
    c->frame = snd_pcm_format_physical_width(io->format) / 8 * io->channels;
    c->ring = realloc(c->ring, io->buffer_size * c->frame);
    c->played = c->written = 0;
    c->running = c->paused = c->xrun = false;
    fprintf(c->log, "# %s %u Hz, %u ch, buffer %lu, period %lu\n", snd_pcm_format_name(io->format),
            io->rate, io->channels, io->buffer_size, io->period_size);
    event(c, "prepare");
    pthread_mutex_unlock(&c->lock);
    return 0;
}

static int card_revents(snd_pcm_ioplug_t *io, struct pollfd *fd, unsigned int n,
                        unsigned short *revents) {
    card_t *c = io->private_data;
    uint64_t ticks;
    if (read(c->timer, &ticks, sizeof ticks) < 0) { /* not due yet */ }
    pthread_mutex_lock(&c->lock);
    advance(c);
    bool room = io->buffer_size - (c->written - c->played) >= io->period_size;
    *revents = c->xrun ? POLLOUT | POLLERR : room ? POLLOUT : 0;
    pthread_mutex_unlock(&c->lock);
    return 0;
}

static int card_close(snd_pcm_ioplug_t *io) {
    card_t *c = io->private_data;
    c->closing = true;
    pthread_join(c->clock, NULL);
    event(c, "close");
    fclose(c->log);
    close(c->record);
    close(c->busy);
    close(c->timer);
    free(c->ring);
    free(c);
    return 0;
}

static const snd_pcm_ioplug_callback_t with_pause = {
    .start = card_start,
    .stop = card_stop,
    .pointer = card_pointer,
    .transfer = card_transfer,
    .prepare = card_prepare,
    .close = card_close,
    .poll_revents = card_revents,
    .pause = card_pause,
};

SND_PCM_PLUGIN_DEFINE_FUNC(testcard) {
    static snd_pcm_ioplug_callback_t without_pause;
    const char *path = NULL;
    long ppm = 0, pause = 1;
    snd_config_iterator_t i, next;
    snd_config_for_each(i, next, conf) {
        snd_config_t *n = snd_config_iterator_entry(i);
        const char *id;
        if (snd_config_get_id(n, &id) < 0) continue;
        if (!strcmp(id, "record")) snd_config_get_string(n, &path);
        else if (!strcmp(id, "ppm")) snd_config_get_integer(n, &ppm);
        else if (!strcmp(id, "pause")) snd_config_get_integer(n, &pause);
    }
    if (!path || stream != SND_PCM_STREAM_PLAYBACK) return -EINVAL;
    char side[4096];
    snprintf(side, sizeof side, "%s.lock", path);
    int busy = open(side, O_CREAT | O_RDWR | O_CLOEXEC, 0600);
    if (busy < 0) return -errno;
    if (flock(busy, LOCK_EX | LOCK_NB) < 0) {
        close(busy);
        return -EBUSY;
    }
    card_t *c = calloc(1, sizeof *c);
    pthread_mutex_init(&c->lock, NULL);
    c->busy = busy;
    c->record = open(path, O_CREAT | O_WRONLY | O_APPEND | O_CLOEXEC, 0600);
    c->total = lseek(c->record, 0, SEEK_END) / 8;
    snprintf(side, sizeof side, "%s.log", path);
    c->log = fopen(side, "ae");
    c->rate_factor = 1 + ppm / 1e6;
    c->timer = timerfd_create(CLOCK_MONOTONIC, TFD_NONBLOCK | TFD_CLOEXEC);
    struct itimerspec every = {{0, 2000000}, {0, 2000000}};
    timerfd_settime(c->timer, 0, &every, NULL);
    without_pause = with_pause;
    without_pause.pause = NULL;
    c->io.version = SND_PCM_IOPLUG_VERSION;
    c->io.name = "dsone test card";
    c->io.callback = pause ? &with_pause : &without_pause;
    c->io.private_data = c;
    c->io.poll_fd = c->timer;
    c->io.poll_events = POLLIN;
    int err = snd_pcm_ioplug_create(&c->io, name, stream, mode);
    if (err < 0) return err;
    /* 32-bit only, like most USB DACs: 24-bit audio is padded, never rounded. */
    unsigned access[] = {SND_PCM_ACCESS_RW_INTERLEAVED};
    unsigned formats[] = {SND_PCM_FORMAT_S32_LE};
    unsigned rates[] = {44100, 48000, 88200, 96000, 176400, 192000};
    snd_pcm_ioplug_set_param_list(&c->io, SND_PCM_IOPLUG_HW_ACCESS, 1, access);
    snd_pcm_ioplug_set_param_list(&c->io, SND_PCM_IOPLUG_HW_FORMAT, 1, formats);
    snd_pcm_ioplug_set_param_list(&c->io, SND_PCM_IOPLUG_HW_RATE, 6, rates);
    snd_pcm_ioplug_set_param_minmax(&c->io, SND_PCM_IOPLUG_HW_CHANNELS, 2, 2);
    snd_pcm_ioplug_set_param_minmax(&c->io, SND_PCM_IOPLUG_HW_PERIOD_BYTES, 256, 1 << 20);
    snd_pcm_ioplug_set_param_minmax(&c->io, SND_PCM_IOPLUG_HW_BUFFER_BYTES, 1024, 4 << 20);
    snd_pcm_ioplug_set_param_minmax(&c->io, SND_PCM_IOPLUG_HW_PERIODS, 2, 1024);
    event(c, "open");
    pthread_create(&c->clock, NULL, clock_thread, c);
    *pcmp = c->io.pcm;
    return 0;
}
SND_PCM_PLUGIN_SYMBOL(testcard);

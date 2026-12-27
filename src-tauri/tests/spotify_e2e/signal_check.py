"""Decodes the test signal of signal.h out of recorded 32-bit stereo frames."""

import numpy as np

M48 = np.uint64(0xFFFFFFFFFFFF)
SILENCE = -1
BROKEN = -2


def _u(x):
    return np.uint64(x)


def _unxor(w, shift):
    r = w.copy()
    for _ in range(48 // shift):
        r = w ^ (r >> _u(shift))
    return r


def decode(frames):
    """`frames`: int32 array (n, 2). Returns (track, index); track is SILENCE
    or BROKEN where the frame is not an intact frame of the signal."""
    padded = (frames & 0xFF).any(axis=1)
    half = (frames.astype(np.int64) >> 8 & 0xFFFFFF).astype(np.uint64)
    w = half[:, 0] << _u(24) | half[:, 1]
    silent = w == 0
    with np.errstate(over="ignore"):
        w = _unxor(w, 25)
        w = w * _u(pow(0xBF58476D1CE5, -1, 1 << 48)) & M48
        w = _unxor(w, 23)
        w = w * _u(pow(0x9E3779B97F4B, -1, 1 << 48)) & M48
        w = _unxor(w, 25)
        track, index, check = w >> _u(40), w >> _u(12) & _u(0xFFFFFFF), w & _u(0xFFF)
        # Computed on 64 bits, as in signal.h.
        good = (index * _u(2654435761) + track * _u(40503) + _u(0xABC)) >> _u(7) & _u(0xFFF)
    track = track.astype(np.int64)
    track[(check != good) | padded] = BROKEN
    track[silent & ~padded] = SILENCE
    return track, index.astype(np.int64)


def runs(track, index):
    """Uninterrupted pieces: list of (first frame, count, track, first index)."""
    if not len(track):
        return []
    follows = (track[1:] == track[:-1]) & ((track[1:] < 0) | (index[1:] == index[:-1] + 1))
    starts = np.concatenate(([0], np.flatnonzero(~follows) + 1))
    ends = np.concatenate((starts[1:], [len(track)]))
    return [(int(s), int(e - s), int(track[s]), int(index[s])) for s, e in zip(starts, ends)]

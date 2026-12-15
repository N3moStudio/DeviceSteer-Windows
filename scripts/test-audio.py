"""Test raw stereo AAC-ELD via build-hevc.sh linux, with no device or encoder."""
import ctypes as c
from pathlib import Path
import sys


def access_unit(active):
    # One scale-factor band with optional perceptual noise substitution (AAC
    # codebook 13), zero energy in the opposite channel, no M/S stereo or TNS.
    bits = "00000100"
    for channel in ("left", "right"):
        bits += "10100000"  # global gain
        if active == channel:
            bits += "1101" + "00001" + "100000000"
        else:
            bits += "0000" + "00001"
        bits += "0"
    bits += "0" * (-len(bits) % 8)
    return int(bits, 2).to_bytes(len(bits) // 8, "big")


lib = c.CDLL(str(Path(sys.argv[1]).resolve()))
lib.ds_audio_open.argtypes = []
lib.ds_audio_open.restype = c.c_void_p
lib.ds_audio_close.argtypes = [c.c_void_p]
lib.ds_audio_close.restype = None
decode = lib.ds_audio_decode
decode.argtypes = [c.c_void_p, c.c_void_p, c.c_int, c.c_void_p, c.c_size_t]
decode.restype = c.c_int

n = 480 * 2
size = n * c.sizeof(c.c_int16)
pcm = (c.c_int16 * (n + 32))()
for active in ("left", "right", "neither"):
    data = access_unit(active)
    ctx = lib.ds_audio_open()
    assert ctx
    try:
        c.memset(pcm, 0x55, c.sizeof(pcm))
        assert decode(ctx, data, len(data), pcm, size - 1) < 0
        assert decode(ctx, None, 0, pcm, size) < 0
        assert decode(ctx, bytes(8193), 8193, pcm, size) < 0
        assert all(v == 0x5555 for v in pcm)
        for _ in range(12):
            assert decode(ctx, data, len(data), pcm, size) == size
            assert any(pcm[:n:2]) == (active == "left")
            assert any(pcm[1:n:2]) == (active == "right")
        # Drain the previous sound before bypassing the decoder during silence.
        for _ in range(4):
            assert decode(ctx, bytes(4), 4, pcm, size) == size
        assert not any(pcm[:n])
        quiet = access_unit("neither")
        assert decode(ctx, quiet, len(quiet), pcm, size) == size
        assert not any(pcm[:n])
        assert all(v == 0x5555 for v in pcm[n:])
        print(f"AAC-ELD, active channel {active}, 480 stereo samples and guards OK")
    finally:
        lib.ds_audio_close(ctx)

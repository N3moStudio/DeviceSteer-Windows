"""Exercise the decoder ABI with synthetic HEVC keyframes and dependent frames.
Needs the Linux build from build-hevc.sh linux and the ffmpeg CLI with libx265.
Add --measure-readback for repeated isolated CPU readback memory measurements.
"""
import ctypes as c
import re
import statistics
import subprocess
import sys
import tempfile
import zlib
from pathlib import Path


def test_readback(build, measure):
    # Compile the Windows adapter's pixel-layout code without the driver.
    # A standalone .so still supports the ordinary decoder ABI tests below.
    scripts = Path(__file__).resolve().parent
    archives = [build / lib / (lib + '.a') for lib in ('libavcodec', 'libswscale', 'libavutil')]
    if not (build / 'src/libavcodec/avcodec.h').is_file() or not all(a.is_file() for a in archives):
        if measure:
            raise SystemExit('Use the library from build-hevc.sh linux for readback measurements.')
        return
    with tempfile.TemporaryDirectory() as folder:
        fixture = Path(folder) / 'readback'
        subprocess.run(['cc', '-Wall', '-Wextra', '-Werror', '-O3',
                        '-I', scripts.parent / 'crates/native/codec', '-I', build, '-I', build / 'src',
                        scripts / 'test-readback.c', *archives, '-pthread', '-lm', '-o', fixture],
                       check=True)
        for bpc, name in [('1', 'NV12'), ('2', 'P010')]:
            peaks = [[], []]
            hashes = set()
            for trial in range(7 if measure else 1):
                for mode in (trial % 2, 1 - trial % 2):
                    digest, rss = subprocess.check_output(
                        [fixture, str(mode), bpc, '30' if measure else '3']).split()
                    hashes.add(digest)
                    peaks[mode].append(int(rss) / 1024)
            assert len(hashes) == 1, (name, hashes)
            print(name, 'padded readback, guard checks and scaled/full pixel checksums passed')
            if measure:
                old, new = map(statistics.median, peaks)
                print(f'{name} synthetic conversion median peak RSS (MiB), '
                      f'copy {old:.2f}, mapped {new:.2f}, saved {old-new:.2f}')


library = Path(sys.argv[1]).resolve()
test_readback(library.parent, '--measure-readback' in sys.argv[2:])
lib = c.CDLL(str(library))
ptr, integer = c.c_void_p, c.c_int
lib.ds_open.argtypes = [integer]
lib.ds_open.restype = ptr
lib.ds_close.argtypes = [ptr]
lib.ds_close.restype = None
lib.ds_send.argtypes = [ptr, ptr, integer]
lib.ds_send.restype = integer
lib.ds_render.argtypes = [ptr, integer, integer, integer, integer, ptr, integer, c.c_size_t]
lib.ds_render.restype = integer
lib.ds_flush.argtypes = [ptr]
lib.ds_flush.restype = None
lib.ds_dimensions.argtypes = [ptr, c.POINTER(integer), c.POINTER(integer)]
lib.ds_dimensions.restype = None

for fmt,w,h in [('yuv420p',1328,2880),('yuv420p10le',1328,2880),('yuv420p',480,800)]:
    # Access unit delimiters provide the same framing as DeviceSteer's RTP assembler.
    stream = subprocess.check_output(['ffmpeg','-nostdin','-loglevel','error','-f','lavfi',
        '-i',f'testsrc2=size={w}x{h}:rate=30','-frames:v','10','-pix_fmt',fmt,
        '-c:v','libx265','-tune','zerolatency','-preset','ultrafast','-x265-params',
        'log-level=error:aud=1:pools=none:frame-threads=1:keyint=60:repeat-headers=1',
        '-f','hevc','-'])
    units = re.split(b'\x00\x00\x00?\x01\x46\x01.',stream,flags=re.DOTALL)
    assert len(units)==11,len(units)
    ctx = lib.ds_open(0)
    assert ctx
    try:
        for out_w,out_h in [(448,960),(w-8,h-12)]:
            lib.ds_flush(ctx)
            size = out_w*out_h*4 + 64
            buf = c.create_string_buffer(size+64)
            hashes = set()
            for unit in units[1:]:
                assert lib.ds_send(ctx,unit,len(unit))==1
                width, height = integer(), integer()
                lib.ds_dimensions(ctx,c.byref(width),c.byref(height))
                assert (width.value,height.value) == (w,h)
                args = [ctx,w-8,h-12,out_w,out_h,buf,out_w*4]
                assert lib.ds_render(*args,size-1)<0
                assert lib.ds_render(*args,size)==0
                assert buf[size:] == bytes(64)
                assert buf[3:out_w*out_h*4:4].count(255) > out_w*out_h*0.98
                hashes.add(zlib.crc32(buf[:size]))
            assert len(hashes)==10
            print(fmt,w,h,'->',out_w,out_h,'10 distinct frames, flush, guard and size checks passed')
    finally:
        lib.ds_close(ctx)

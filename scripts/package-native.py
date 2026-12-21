"""Package the Rust viewer, instructions, optional local meter and dependency notices."""
import argparse
import hashlib
import json
import os
import re
import struct
import subprocess
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

root = Path(__file__).resolve().parents[1]
target = Path(os.environ.get('CARGO_TARGET_DIR', 'target')).resolve()
architectures = {
    'arm64': ('aarch64-pc-windows-gnullvm', 'ARM64', 0xAA64),
    'x64': ('x86_64-pc-windows-gnullvm', 'x64', 0x8664),
}
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('arch', nargs='?', choices=architectures, default='arm64')
arch = parser.parse_args().arch
triple, label, machine = architectures[arch]
name = f'DeviceSteer-Preview22-{label}'


def windows_binary(path):
    data = path.read_bytes()
    pe = struct.unpack_from('<I', data, 60)[0]
    if data[:2] != b'MZ' or data[pe:pe+6] != b'PE\0\0' + struct.pack('<H', machine):
        raise ValueError(f'Expected a native {label} image in {path}')
    return data


exe = 'devicesteer-native.exe'
data = windows_binary(target / triple / 'release' / exe)
if b'webview2loader.dll' in data.lower():
    raise ValueError('Unexpected WebView2 reference')

files = {exe: data, 'START HERE.txt': (root / 'crates/native/README.md').read_bytes()}
# Bundle only the HEVC adapter, not an ffmpeg command-line installation.
codec_dir = Path(os.environ.get('HEVC_BUILD_DIR', target / 'hevc'))
dll = windows_binary(codec_dir / arch / 'DeviceSteerHEVC.dll')
for symbol in (b'ds_present', b'ds_open', b'ds_close', b'ds_send', b'ds_render',
               b'ds_dimensions', b'ds_flush', b'ds_set_processor',
               b'ds_audio_open', b'ds_audio_close', b'ds_audio_decode',
               b'ds_audio_play', b'ds_audio_signal', b'ds_audio_delay', b'ds_audio_test',
               b'ds_aac_open', b'ds_aac_close', b'ds_aac_encode'):
    if symbol + b'\0' not in dll:
        raise ValueError(f'Missing {symbol!r}')
files['DeviceSteerHEVC.dll'] = dll
files['Licenses/COPYING.LGPLv2.1'] = (codec_dir / 'ffmpeg-8.1.4/COPYING.LGPLv2.1').read_bytes()
files['Licenses/FFmpeg.txt'] = (root / 'crates/native/codec/NOTICE.txt').read_bytes()
for path in ['LICENSE', 'THIRD_PARTY_NOTICES.md', 'crates/native/assets/OFL.txt',
             'crates/native/CONNECTIVITY.md', 'crates/native/Measure-DeviceSteer.ps1']:
    files[Path(path).name] = (root / path).read_bytes()

# Include licenses for the native target and its build tools, excluding the older Web UI.
tree = subprocess.check_output(['cargo', 'tree', '--locked', '-p', 'devicesteer-native',
    '--target', triple, '--prefix', 'none', '--edges', 'normal,build', '--format', '{p}'],
    cwd=root, text=True)
wanted = {tuple(line.split()[:2]) for line in tree.splitlines()}
meta = json.loads(subprocess.check_output(['cargo', 'metadata', '--locked',
    '--format-version', '1', '--filter-platform', triple], cwd=root))
inventory = ['The Inter font is covered by OFL.txt. Rust dependencies and build tools follow.']
texts = {}
for p in meta['packages']:
    if (not p['source'] and p['name'] != 'idevice') or (p['name'], 'v'+p['version']) not in wanted:
        continue
    ids = []
    for item in sorted(Path(p['manifest_path']).parent.iterdir()):
        if item.is_file() and re.match(r'^(licen[cs]e|copying|notice|copyright)(?:$|[._-])', item.name, re.I):
            blob = item.read_bytes()
            if blob and b'\0' not in blob:
                ids.append(str(texts.setdefault(blob, len(texts)+1)))
    inventory.append(' | '.join([p['name'], p['version'], p['license'] or '',
                                 p['repository'] or p['source'], ', '.join(ids)]))
inventory.extend(f"\n=== {v} ===\n{k.decode('utf8','replace')}" for k,v in texts.items())
files['Library notices.txt'] = '\n'.join(inventory).encode()
files['SHA256SUMS.txt'] = ''.join(f'{hashlib.sha256(b).hexdigest()}  {k}\r\n' for k,b in files.items()).encode()
output = target / (name + '.zip')
with ZipFile(output, 'w', compression=ZIP_DEFLATED, compresslevel=8) as z:
    for k,b in files.items():
        z.writestr(name+'/'+k, b)
with ZipFile(output) as z:
    if z.testzip() or any(z.read(name+'/'+k) != b for k,b in files.items()):
        raise ValueError('Package verification failed')
print(output)

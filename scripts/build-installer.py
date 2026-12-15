"""Build a per-user Windows installer from a packaged native viewer on Linux."""
import argparse
import hashlib
import re
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
APP = 'devicesteer-native.exe'
CODEC = 'DeviceSteerHEVC.dll'


def read_package(archive, preview, arch):
    prefix = archive.stem + '/'
    files = {}
    seen = {'uninstall.exe'}
    with ZipFile(archive) as package:
        for entry in package.infolist():
            name = entry.filename.removeprefix(prefix)
            # The names are also emitted into the NSIS uninstall instructions.
            if (name == entry.filename or name.casefold() in seen or
                    not re.fullmatch(r'(Licenses/)?[A-Za-z0-9][ A-Za-z0-9_.-]*', name)
                    or name.endswith((' ', '.'))):
                raise ValueError(f'Unexpected package entry {entry.filename!r}')
            seen.add(name.casefold())
            files[name] = package.read(entry)

    checksums = files['SHA256SUMS.txt'].decode().splitlines()
    expected = [f'{hashlib.sha256(data).hexdigest()}  {name}'
                for name, data in files.items() if name != 'SHA256SUMS.txt']
    if sorted(checksums) != sorted(expected):
        raise ValueError('The payload does not match SHA256SUMS.txt')
    machine = {'ARM64': 0xAA64, 'x64': 0x8664}[arch]
    for name in (APP, CODEC):
        data = files[name]
        pe = struct.unpack_from('<I', data, 60)[0]
        if data[:2] != b'MZ' or data[pe:pe+6] != b'PE\0\0' + struct.pack('<H', machine):
            raise ValueError(f'Expected a native {arch} image in {name}')
    if f'Preview {preview}\0'.encode('utf-16-le') not in files[APP]:
        raise ValueError('The preview number does not match the application')
    return files


def stage(work, files):
    deletes = []
    for name, data in files.items():
        dest = work / 'payload' / name
        dest.parent.mkdir(exist_ok=True, parents=True)
        dest.write_bytes(data)
        windows_name = name.replace('/', '\\')
        deletes.append(f'Delete "$INSTDIR\\{windows_name}"\n')
    (work / 'remove.nsh').write_text(''.join(deletes))

    # Use the same transparent PNG resources as crates/native/build.rs.
    sizes = (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
    images = bytearray()
    directory = bytearray(struct.pack('<HHH', 0, 1, len(sizes)))
    for n in sizes:
        png = (ROOT / f'crates/native/assets/icon-{n}.png').read_bytes()
        if png not in files[APP]:
            raise ValueError(f'The app and installer icons differ at {n}px')
        directory += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(png),
                                 6 + 16 * len(sizes) + len(images))
        images.extend(png)
    (work / 'DeviceSteer.ico').write_bytes(directory + images)


def build(archive):
    match = re.fullmatch(r'DeviceSteer-Preview([1-9][0-9]{0,3})-(ARM64|x64)\.zip', archive.name)
    if not match:
        raise ValueError('Expected DeviceSteer-PreviewN-ARM64.zip or DeviceSteer-PreviewN-x64.zip')
    preview, arch = match.groups()
    files = read_package(archive, preview, arch)
    kib = (sum(map(len, files.values())) + 1023) // 1024
    output = archive.with_name(f'DeviceSteer-Preview{preview}-Setup-{arch}.exe')
    sevenzip = shutil.which('7z') or shutil.which('7zz')
    if not sevenzip:
        raise SystemExit('Install 7-Zip to verify the NSIS payload.')
    with tempfile.TemporaryDirectory(dir=archive.parent) as tmp:
        work = Path(tmp)
        stage(work, files)
        subprocess.run(['makensis', '-WX', '-V2', '-NOCD', f'-DPREVIEW={preview}', f'-DARCH={arch}', f'-DKIB={kib}',
                        ROOT / 'installer/devicesteer.nsi'], cwd=work, check=True)
        setup = work / output.name
        if b'requestedExecutionLevel level="asInvoker"' not in setup.read_bytes():
            raise ValueError('Setup must run as the current user')
        subprocess.run([sevenzip, 'x', '-bso0', '-overified', output.name], cwd=work, check=True)
        for name, data in files.items():
            if (work / 'verified' / name).read_bytes() != data:
                raise ValueError(f'Installer verification failed for {name}')
        setup.replace(output)
    print(output)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path, help='DeviceSteer-PreviewN-ARM64.zip or DeviceSteer-PreviewN-x64.zip')
    build(parser.parse_args().archive.resolve())

"""Build a per-user Windows installer from a packaged native viewer."""
import argparse
import hashlib
import os
import re
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import urlsplit
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parents[1]
APP = 'devicesteer-native.exe'
CODEC = 'DeviceSteerHEVC.dll'
SUMS = 'SHA256SUMS.txt'
# Only these files may enter Setup or its uninstall instructions. Keep in
# sync with package-native.py. A checksum alone cannot authorize extra files.
PAYLOAD = frozenset({
    APP, CODEC, SUMS, 'START HERE.txt', 'CONNECTIVITY.md', 'LICENSE',
    'Licenses/COPYING.LGPLv2.1', 'Licenses/FFmpeg.txt', 'THIRD_PARTY_NOTICES.md',
    'OFL.txt', 'Measure-DeviceSteer.ps1', 'Library notices.txt',
})
MAX_PACKAGE = 128 * 1024 * 1024


def manifest(files):
    return [f'{hashlib.sha256(data).hexdigest()}  {name}'
            for name, data in files.items() if name != SUMS]


def read_package(archive, preview, arch):
    prefix = archive.stem + '/'
    files = {}
    if archive.stat().st_size > MAX_PACKAGE:
        raise ValueError('Unexpected archive size')
    with ZipFile(archive) as package:
        entries = package.infolist()
        if (len(entries) != len(PAYLOAD) or
                {e.orig_filename for e in entries} != {prefix + n for n in PAYLOAD}):
            raise ValueError('Expected the exact viewer payload with no duplicates')
        if sum(e.file_size for e in entries) > MAX_PACKAGE:
            raise ValueError('Unexpected extracted size')
        for entry in entries:
            name = entry.orig_filename.removeprefix(prefix)
            files[name] = package.read(entry)

    checksums = files[SUMS].decode().splitlines()
    if sorted(checksums) != sorted(manifest(files)):
        raise ValueError('The payload does not match SHA256SUMS.txt')
    machine = {'ARM64': 0xAA64, 'x64': 0x8664}[arch]
    for name in (APP, CODEC):
        data = files[name]
        if len(data) < 64:
            raise ValueError(f'Truncated Windows image in {name}')
        pe = struct.unpack_from('<I', data, 60)[0]
        if data[:2] != b'MZ' or data[pe:pe+6] != b'PE\0\0' + struct.pack('<H', machine):
            raise ValueError(f'Expected a native {arch} image in {name}')
    if f'Preview {preview}\0'.encode('utf-16-le') not in files[APP]:
        raise ValueError('The preview number does not match the application')
    return files


def stage(work, files):
    deletes = []
    probes = []
    for name, data in files.items():
        dest = work / 'payload' / name
        dest.parent.mkdir(exist_ok=True, parents=True)
        dest.write_bytes(data)
        windows_name = name.replace('/', '\\')
        deletes.append(f'Delete "$INSTDIR\\{windows_name}"\n')
        probes.append(f'!insertmacro RequireClosed "$INSTDIR\\{windows_name}"\n')
    (work / 'remove.nsh').write_text(''.join(deletes))
    (work / 'preflight.nsh').write_text(''.join(probes))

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


class Signer:
    """Use the current user's Windows certificate store. No PFX or password."""

    def __init__(self, tool, thumbprint, timestamp):
        if not re.fullmatch('[a-fA-F0-9]{40}', thumbprint):
            raise ValueError('Use the 40 hexadecimal characters of the certificate thumbprint')
        url = urlsplit(timestamp)
        if url.scheme != 'https' or not url.hostname or url.username is not None:
            raise ValueError('Use an HTTPS timestamp URL without credentials')
        self.commands = [
            [str(tool), 'sign', '/sha1', thumbprint, '/fd', 'SHA256',
             '/tr', timestamp, '/td', 'SHA256'],
            [str(tool), 'verify', '/pa', '/all', '/tw'],
        ]

    def sign(self, path):
        original = path.read_bytes()
        for command in self.commands:
            subprocess.run([*command, path], check=True)
        if path.read_bytes() == original:
            raise ValueError(f'Signing did not modify {path.name}')

    def prepare(self, work, files):
        for name in (APP, CODEC):
            binary = work / 'payload' / name
            self.sign(binary)
            files[name] = binary.read_bytes()
        files[SUMS] = ('\r\n'.join(manifest(files)) + '\r\n').encode()
        (work / 'payload' / SUMS).write_bytes(files[SUMS])
        # NSIS runs this hook on the temporary uninstaller before embedding it.
        # Keep all publisher-supplied arguments out of NSIS and the command shell.
        (work / 'sign_uninstaller.py').write_text(
            'import pathlib, shutil, subprocess, sys\n'
            'original = pathlib.Path(sys.argv[1])\n'
            'target = pathlib.Path(__file__).with_name("Uninstall.exe")\n'
            'shutil.copyfile(original, target)\n'
            f'for cmd in {self.commands!r}:\n'
            '    subprocess.run([*cmd, target], check=True)\n'
            'if target.read_bytes() == original.read_bytes():\n'
            '    raise ValueError("Uninstaller signing made no change")\n'
            'shutil.copyfile(target, original)\n'
            'target.with_name("uninstaller.ok").touch()\n',
            encoding='utf-8')


def build(archive, signer=None):
    match = re.fullmatch(r'DeviceSteer-Preview([1-9][0-9]{0,3})-(ARM64|x64)\.zip', archive.name)
    if not match:
        raise ValueError('Expected DeviceSteer-PreviewN-ARM64.zip or DeviceSteer-PreviewN-x64.zip')
    preview, arch = match.groups()
    files = read_package(archive, preview, arch)
    output = archive.with_name(f'DeviceSteer-Preview{preview}-Setup-{arch}.exe')
    signed = archive.with_name(archive.stem + '-signed')
    if signer and signed.exists():
        raise FileExistsError(f'Refusing to replace signed release folder {signed}')
    sevenzip = shutil.which('7z') or shutil.which('7zz')
    if not sevenzip:
        raise SystemExit('Install 7-Zip to verify the NSIS payload.')
    with tempfile.TemporaryDirectory(dir=archive.parent) as tmp:
        work = Path(tmp)
        flags = ['WX', 'V2', 'NOCD', f'DPREVIEW={preview}', f'DARCH={arch}']
        stage(work, files)
        if signer:
            signer.prepare(work, files)
            flags.append('DSIGN_UNINSTALLER')
        flags.append(f'DKIB={(sum(map(len, files.values())) + 1023) // 1024}')
        prefix = '/' if os.name == 'nt' else '-'
        subprocess.run(['makensis', *(prefix + flag for flag in flags),
                        ROOT / 'installer/devicesteer.nsi'], cwd=work, check=True)
        setup = work / output.name
        if signer:
            if not (work / 'uninstaller.ok').is_file():
                raise ValueError('Uninstaller signing did not complete')
            signer.sign(setup)
        if b'requestedExecutionLevel level="asInvoker"' not in setup.read_bytes():
            raise ValueError('Setup must run as the current user')
        subprocess.run([sevenzip, 'x', '-bso0', '-overified', output.name], cwd=work, check=True)
        for name, data in files.items():
            if (work / 'verified' / name).read_bytes() != data:
                raise ValueError(f'Installer verification failed for {name}')
        if signer:
            release = work / 'release'
            release.mkdir()
            updated = release / archive.name
            with ZipFile(updated, 'w', compression=ZIP_DEFLATED) as package:
                for name, data in files.items():
                    package.writestr(archive.stem + '/' + name, data)
            if read_package(updated, preview, arch) != files:
                raise ValueError('Signed ZIP failed verification')
            setup.replace(release / output.name)
            release.rename(signed)
            output = signed / output.name
        else:
            setup.replace(output)
    print(output)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('archive', type=Path, help='DeviceSteer-PreviewN-ARM64.zip or DeviceSteer-PreviewN-x64.zip')
    parser.add_argument('--sign-thumbprint', help='Windows signing certificate thumbprint')
    parser.add_argument('--signtool', type=Path, help='Absolute path to Windows SDK signtool.exe')
    parser.add_argument('--timestamp-url', help='HTTPS RFC 3161 timestamp service')
    args = parser.parse_args()
    signer = None
    options = [args.sign_thumbprint, args.signtool, args.timestamp_url]
    if any(v is not None for v in options):
        if not all(options) or os.name != 'nt':
            parser.error('Signing requires Windows and all three signing options')
        if (not args.signtool.is_absolute() or not args.signtool.is_file()
                or args.signtool.name.casefold() != 'signtool.exe'):
            parser.error('Specify the full path of the Windows SDK signing tool')
        signer = Signer(args.signtool, args.sign_thumbprint, args.timestamp_url)
    build(args.archive.resolve(), signer)

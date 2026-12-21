"""Offline checks for the installer builder. No certificates or Windows tools needed."""
import runpy
import struct
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile

builder = runpy.run_path(Path(__file__).resolve().parents[1] / 'scripts/build-installer.py')
APP, CODEC, SUMS = (builder[k] for k in ('APP', 'CODEC', 'SUMS'))


def image():
    # A small parser fixture with the expected architecture and version fields.
    return (b'MZ' + bytes(58) + struct.pack('<I', 64) + b'PE\0\0' +
            struct.pack('<H', 0xaa64) + 'Preview 27\0'.encode('utf-16-le'))


class InstallerTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.archive = self.root / 'DeviceSteer-Preview27-ARM64.zip'
        self.files = dict.fromkeys(builder['PAYLOAD'], b'example')
        self.files[APP] = self.files[CODEC] = image()
        self.refresh()

    def refresh(self):
        self.files[SUMS] = '\n'.join(builder['manifest'](self.files)).encode()

    def read(self, arch='ARM64', preview='27'):
        with ZipFile(self.archive, 'w') as package:
            for name, data in self.files.items():
                package.writestr(self.archive.stem + '/' + name, data)
        return builder['read_package'](self.archive, preview, arch)

    def test_expected_files_and_metadata(self):
        self.assertEqual(self.read(), self.files)
        with self.assertRaises(ValueError):
            self.read(arch='x64')
        with self.assertRaises(ValueError):
            self.read(preview='15')
        self.files[APP] = b'MZ'
        self.refresh()
        with self.assertRaises(ValueError):
            self.read()

    def test_extra_or_missing_files_with_valid_hashes(self):
        self.files['extra.txt'] = b'unknown'
        self.refresh()
        with self.assertRaises(ValueError):
            self.read()
        del self.files['extra.txt']
        del self.files['LICENSE']
        self.refresh()
        with self.assertRaises(ValueError):
            self.read()

    def test_bad_hash(self):
        self.files[CODEC] += b'damaged'
        with self.assertRaises(ValueError):
            self.read()

    def test_signing_never_silently_falls_back(self):
        signer = builder['Signer']('test-tool', '0' * 40, 'https://timestamp.invalid')
        binary = self.root / APP
        binary.write_bytes(image())
        with patch('subprocess.run') as run:
            with self.assertRaises(ValueError):
                signer.sign(binary)
            self.assertEqual(run.call_count, 2)
            for call in run.call_args_list:
                self.assertTrue(call.kwargs['check'])
            run.side_effect = subprocess.CalledProcessError(1, 'test-tool')
            with self.assertRaises(subprocess.CalledProcessError):
                signer.sign(binary)

    def test_signing_rehashes_both_files_in_staging(self):
        signer = builder['Signer']('test-tool', '0' * 40, 'https://timestamp.invalid')
        staging = self.root / 'payload'
        staging.mkdir()
        for name in (APP, CODEC):
            (staging / name).write_bytes(image())

        def edit(path):
            path.write_bytes(path.read_bytes() + b'fixture')

        with patch.object(signer, 'sign', side_effect=edit):
            signer.prepare(self.root, self.files)
        self.assertEqual(self.read(), self.files)
        for name in (APP, CODEC, SUMS):
            self.assertEqual((staging / name).read_bytes(), self.files[name])
        self.assertNotEqual(self.files[APP], image())


if __name__ == '__main__':
    unittest.main()

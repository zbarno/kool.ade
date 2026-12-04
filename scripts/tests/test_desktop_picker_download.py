import hashlib
import importlib.util
import io
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from urllib.error import HTTPError

SCRIPT = Path(__file__).resolve().parents[1] / "stage-desktop-qa-picker.py"
SPEC = importlib.util.spec_from_file_location("picker_download", SCRIPT)
picker = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(picker)


class PickerDownloadTests(unittest.TestCase):
    def test_archive_fallback_must_match_the_locked_bytes(self):
        data = b"locked package"
        packages = {"demo.deb": {"path": "pool/main/d/demo.deb", "size": len(data),
                                 "sha256": hashlib.sha256(data).hexdigest()}}
        for response in (data, b"x" * len(data)):
            with self.subTest(matches=response == data), TemporaryDirectory() as root:
                unavailable = HTTPError("snapshot", 503, "unavailable", {}, None)
                output = Path(root) / "packages"
                with patch.object(picker, "urlopen", side_effect=[unavailable, io.BytesIO(response)]) as fetch:
                    if response == data:
                        picker.download(output, "20260101T000000Z", packages)
                        picker.verify(output, packages)
                    else:
                        with self.assertRaises(ValueError):
                            picker.download(output, "20260101T000000Z", packages)
                        self.assertFalse(output.exists())
                self.assertEqual(fetch.call_args_list[1].args[0],
                                 "https://archive.ubuntu.com/ubuntu/pool/main/d/demo.deb")
